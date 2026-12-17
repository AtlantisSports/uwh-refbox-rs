use self::infraction::InfractionDetails;
use super::{APP_NAME, fl};
use crate::live_updates::{
    LiveFrame, LiveInputs, StatsFrame, live_frame,
    sender::{LIVE_TIMING, spawn_live_sender},
    stats_frame,
    stats_sender::{STATS_TIMING, spawn_stats_sender},
};
use crate::panic_text::panic_reason;
use crate::portal_manager::link_session::NoteSite;
use crate::tournament_manager::placement::ScheduledGame;
use crate::{
    beep_test::{cadence::TournamentManager as BeepTestManager, snapshot::BeepTestSnapshot},
    config::{Config, CustomSite, GameSource, Mode, RemoteSource, effective_live_updates},
    penalty_editor::*,
    portal_manager::{
        DiscardEpoch, ItemId, PortalEvent, PortalManager, SelectedEventId, SharedAccessKeys,
        SharedUwhPortalClient, UwhPortalIo, site_did_not_answer,
    },
    sound_controller::*,
    tournament_manager::{penalty::*, *},
};
use futures_lite::Stream;
use iced::{
    Element, Length, Subscription, Task, Theme,
    application::Appearance,
    event,
    keyboard::{self, Key, key::Named},
    mouse,
    widget::column,
    window,
};
use log::*;
use std::{
    borrow::Cow,
    cmp::min,
    collections::{BTreeMap, BTreeSet},
    panic::{AssertUnwindSafe, catch_unwind},
    process::Child,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::{
    sync::{mpsc, watch},
    time::{Duration, Instant, sleep, sleep_until, timeout_at},
};
use tokio_serial::SerialPortBuilder;
use uwh_common::{
    bundles::*,
    color::Color,
    config::Game as GameConfig,
    drawing_support::*,
    game_snapshot::{GamePeriod, GameSnapshot, Infraction, TimeoutSnapshot},
    uwhportal::{
        PortalTokenResponse, RosterPlayer, UwhPortalClient, check_access_key,
        schedule::{DateRange, Event, EventId, GameNumber, Schedule, TeamId},
    },
};

mod view_data;
use view_data::ViewData;

mod view_builders;
use view_builders::{
    beep_test::build_beep_test_page,
    shared_elements::{GameClockFlags, crosses_portal, portal_name_for_mode},
    *,
};

mod message;
use message::*;

pub mod theme;
use theme::*;

pub mod update_sender;
use update_sender::*;

pub(crate) mod languages;
use languages::*;

mod power_control;

mod custom_site;
use custom_site::SiteAddress;

mod event_store;
use event_store::EventStore;

mod offline_recovery;
use offline_recovery::{
    EventFetch, EventFetchRetries, InUse, RetryClock, TokenStatus, event_list_look_due,
    event_list_retry_due, still_wanted, token_recheck_due, token_status_after_error,
};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the operator must hold a used-up team timeout button to revive
/// (give back) one team timeout. Long enough to confirm the hold was intentional.
const TIMEOUT_REVIVE_HOLD_DURATION: Duration = Duration::from_secs(3);

/// Which phase an in-progress timeout-revive long-press is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RevivePhase {
    /// Finger down on a used-up button, counting down to the 3s revive.
    Reviving,
    /// Revived; finger still down. Stays here until release, which confirms the restore.
    Restored,
}

/// An in-progress timeout-revive long-press.
struct ReviveHold {
    color: Color,
    phase: RevivePhase,
    /// Token of the async timer this hold is currently waiting on; a timer whose
    /// token no longer matches the live hold is stale and ignored.
    token: u64,
}

/// Set to `true` by the in-app restart paths (`RestartAndApply` confirmation
/// for a Mode change, `LanguageSelectComplete` with a font-family change).
/// After the iced runtime exits gracefully — closing all windows — `main()`
/// checks this flag and spawns a fresh copy of the executable. This pattern
/// avoids the brief overlap of old + new windows that `std::process::exit(0)`
/// would otherwise produce.
pub static RESTART_PENDING: AtomicBool = AtomicBool::new(false);

/// Map a low-level updater error to the coarse, operator-facing UI error.
fn updater_err_to_ui(e: crate::updater::UpdateError) -> crate::app::message::UpdateUiError {
    use crate::app::message::UpdateUiError as E;
    use crate::updater::UpdateError as U;
    match e {
        U::Network | U::NotJson => E::NoInternet,
        U::RateLimited => E::RateLimited,
        U::NoSpace => E::NoSpace,
        U::NotWritable => E::NotWritable,
        U::AssetMissing | U::BadVersion | U::Checksum | U::Io(_) => E::BadDownload,
    }
}

/// Map a filesystem error from the swap/revert step to the UI error.
fn updater_io_to_ui(e: &std::io::Error) -> crate::app::message::UpdateUiError {
    use crate::app::message::UpdateUiError as E;
    if e.raw_os_error() == Some(28) {
        E::NoSpace
    } else if e.kind() == std::io::ErrorKind::PermissionDenied {
        E::NotWritable
    } else {
        E::BadDownload
    }
}

pub struct RefBoxApp {
    tm: SharedGame,
    /// Cadence engine for BeepTest mode. `Some(_)` only when
    /// `config.mode == Mode::BeepTest`; `None` in Hockey/Rugby modes.
    /// Driven by the `BeepTestTick` subscription, not by the game-clock
    /// `time_updater` stream.
    beep_test_tm: Option<BeepTestManager>,
    /// Most-recent BeepTest snapshot. Held alongside `snapshot` so the
    /// tick handler can compare before/after for sound-trigger decisions
    /// (mirrors `maybe_play_sound`'s use of `self.snapshot`).
    beep_test_snapshot: BeepTestSnapshot,
    config: Config,
    edited_settings: Option<EditableSettings>,
    page_entry_snapshot: Option<PageEntrySnapshot>,
    snapshot: GameSnapshot,
    pen_edit: ListEditor<Penalty, Color>,
    warn_edit: ListEditor<InfractionDetails, Color>,
    foul_edit: ListEditor<InfractionDetails, Option<Color>>,
    /// The keypad page and number as an existing penalty, foul or warning opened
    /// with, used to tell whether it has been changed. `None` for a new entry and for
    /// one marked deleted (applying it unchanged restores it). It may be left over
    /// from an earlier page where it is not used: it can never match another page.
    entry_opened_with: Option<(KeypadPage, u32)>,
    app_state: AppState,
    last_app_state: AppState,
    // The game/timeout clock times captured when the time-edit screen was opened,
    // used to tell whether either time has been changed.
    time_edit_old: (Duration, Option<Duration>),
    /// A schedule reply (the `RecvSchedule` payload) that arrived while TIME EDIT was
    /// open. TIME EDIT holds every clock still, and a reply can revive a court and
    /// start its break under it, which the APPLY that followed then crashed on. So the
    /// reply waits here and is acted on once the page has closed (see
    /// `finish_time_edit_with_held_schedule`, and the catch-all in `update` for any
    /// other way off the page). A second reply during one TIME EDIT replaces the first.
    held_schedule: Option<(EventId, Schedule, u64)>,
    /// A schedule for the linked event arrived while Settings was open. It is stored,
    /// but the next game is left alone until Settings closes (see `close_settings`).
    schedule_arrived_in_settings: bool,
    last_message: Message,
    /// When each colour's GOAL button was last tapped with scorer cap numbers off,
    /// counted or not. Kept by [`goal_tap_is_a_repeat`] to drop a double tap.
    last_goal_tap: BlackWhiteBundle<Option<Instant>>,
    update_sender: UpdateSender,
    uwhportal_client: Option<Arc<Mutex<UwhPortalClient>>>,
    /// Shared handle the background portal task reads to learn the
    /// currently-selected event for its periodic `verify_token` probe.
    /// Kept in lockstep with `current_event_id` via
    /// `set_current_event_id` — every write to `current_event_id` must
    /// go through that helper so the background task sees the latest
    /// selection.
    portal_event_id: SelectedEventId,
    /// Published to the background uploader so it can resolve a key per queued item.
    portal_access_keys: SharedAccessKeys,
    /// The newest live-update frame, read by the live sender. Refreshed after every message by
    /// [`RefBoxApp::refresh_live_frame`]. Present even on a degraded start with no sender, when
    /// its frames simply go nowhere.
    live_frames: watch::Sender<Option<LiveFrame>>,
    /// The newest in-play stats list, read by the stats sender. Refreshed alongside
    /// `live_frames` from the same engine read, and present on a degraded start as that is.
    stats_frames: watch::Sender<Option<StatsFrame>>,
    /// Where `uwhportal_client` actually points, kept in step with every
    /// rebuild. Read to decide whether an Apply would repoint the refbox at a
    /// different site (and so needs the clock and queue guards).
    current_site: SiteTarget,
    /// Bumped every time the client is actually pointed at a different site.
    /// Site-scoped requests carry the value current when they were issued, and
    /// their handlers drop a reply whose stamp no longer matches — see
    /// [`reply_is_current`].
    site_generation: u64,
    /// `--allow-http` inverted, as passed at launch. Governs the built-in
    /// portal only — a custom site derives TLS from the scheme that was typed.
    require_https: bool,
    source: GameSource,
    /// Event data for both remote sources, held apart so neither can be read
    /// as the other. See `event_store::EventStore`.
    events: EventStore,
    /// When to ask for the portal's event list again after a failure.
    event_list_retry: RetryClock,
    /// Schedules and team lists to ask for again because the site could not be reached.
    event_fetch_retries: EventFetchRetries,
    /// When to check the access token again after the site could not be reached.
    token_recheck: RetryClock,
    /// The number of the newest access token check. A reply to an older one is dropped,
    /// so a slow check cannot undo a login made since.
    token_check: u64,
    schedule: Option<Schedule>,
    /// The running game's copy of both teams' cap numbers, taken at kickoff so
    /// an answer from the site that arrives mid-game (the kickoff itself asks for
    /// the next game's teams) cannot move the grid under the operator's hand. Empty
    /// vectors mean "no usable roster" and the number pad is shown.
    game_rosters: BlackWhiteBundle<Vec<u8>>,
    /// Cap numbers for every team the portal has told us about, keyed by portal
    /// team id. Session-only: never written to disk, so a restart with no
    /// network falls back to the number pad until a fetch succeeds.
    team_rosters: BTreeMap<TeamId, Vec<u8>>,
    current_event_id: Option<EventId>,
    current_court: Option<String>,
    /// One-shot: the game number to re-select once the schedule arrives during
    /// a startup link restore; cleared on first use. `None` in normal operation.
    pending_restore_game: Option<GameNumber>,
    /// The next game the operator picked by hand in Settings. A schedule refresh
    /// keeps this game even when the portal marks it skipped (forfeited or not
    /// played); an automatic choice is never kept that way. Cleared when a game
    /// starts and whenever the current event changes.
    next_game_picked_by_hand: Option<GameNumber>,
    /// The game most recently played to a recorded result on this court: the
    /// anchor the schedule search starts from. Advanced only in `handle_game_end`,
    /// and only when the result that was recorded belongs to the game that just
    /// ended — an abandoned or interrupted game leaves it alone. Cleared whenever
    /// it stops being valid for the live event/court (portal switched off, or the
    /// Apply paths that repoint `current_event_id`/`current_court`): a carried-over
    /// anchor points at a real but wrong game and looks entirely plausible.
    last_played: Option<GameNumber>,
    /// The anchor's scheduled start, persisted alongside `last_played` so the
    /// search still works when the anchor game itself has been removed from the
    /// schedule.
    last_played_start: Option<time::OffsetDateTime>,
    /// One-shot: the event whose schedule to fetch once the event list lands
    /// during a startup link restore. Deferred (rather than fetched at startup)
    /// so the schedule arrives after the portal's event list is populated in
    /// `self.events` — `RecvSchedule` requires the event to be present there.
    /// Cleared on first use.
    pending_restore_schedule: Option<EventId>,
    sound: SoundController,
    sim_children: Vec<Child>,
    sim_spawn_config: crate::SimSpawnConfig,
    /// `true` when the refbox was started with `--serial-port`, meaning a
    /// real LED panel is connected. The "Open New Display" button is
    /// disabled in this state so the operator can't fork the panel feed
    /// into a window that competes with the physical display.
    has_led_panel: bool,
    /// Set to `true` the first time the operator presses Start in a
    /// BeepTest session. Gates the Reset button: Reset renders disabled
    /// until this flag is set. The flag is never cleared — Stop and Reset
    /// do not unset it — so it persists for the lifetime of the process.
    beep_test_has_run: bool,
    /// In-memory display layout for BeepTest mode, shown on the player-facing
    /// display. Starts at `Default` every boot and is never persisted (the
    /// game-mode `config.front_display_layout` is untouched). Changed only by
    /// the BeepTest Settings "DISPLAY LAYOUT" picker via
    /// `Message::BeepTestCycleDisplayLayout`.
    beep_test_display_layout: crate::sim_frame::FrontDisplayLayout,
    list_all_events: bool,
    /// `true` when running on a Raspberry Pi (device-tree model check). Gates the
    /// power button's visibility together with `force_power_controls`, and
    /// whether the Pi power actions actually execute.
    is_pi: bool,
    /// `true` when started with `--force-power-controls`: shows the power controls
    /// off-Pi for testing (the Pi actions stay safe no-ops off-Pi).
    force_power_controls: bool,
    mouse_alarm_held: bool,
    spacebar_held: bool,
    /// Whether the DELAY indicator was up at the last update. Only `update()` writes it
    /// (see `refresh_delay_state`); the view reads it to decide between the show and
    /// hide thresholds. A timeout does not touch it.
    delay_showing: bool,
    alarm_delay_token: u64,
    /// The in-progress timeout-revive long-press, if any (`None` = no hold active).
    timeout_revive: Option<ReviveHold>,
    /// Monotonic source of revive-timer tokens (never reset; guards stale timers).
    timeout_revive_token: u64,
    portal_manager: PortalManager,
    /// Where closing the portal detail page should land. `None` (the portal
    /// tile tapped anywhere but the pages `PortalDetailReturn` lists) returns
    /// to the main page.
    portal_detail_return: Option<PortalDetailReturn>,
    /// Receiver half of the portal-manager background task's event
    /// channel. Wrapped in `Arc<Mutex<Option<_>>>` so an iced
    /// Subscription factory can clone the Arc, `.take()` the Receiver
    /// out once on its first activation, and drive the channel from the
    /// stream task without needing a `&mut` on `self` (which iced's
    /// `subscription(&self)` entry point cannot provide).
    portal_event_rx: Arc<Mutex<Option<mpsc::Receiver<PortalEvent>>>>,
    /// Directory holding the persisted config + portal retry queue. Also
    /// where the self-update trial marker is written (next to the config).
    config_dir: std::path::PathBuf,
    /// Canonical path of the running binary, captured at startup before any
    /// self-update swap. `None` if it could not be resolved (the Updates page
    /// then refuses to install/revert rather than guessing a path).
    install_path: Option<std::path::PathBuf>,
    /// argv this process was launched with, replayed by `main()` after an
    /// in-app restart. Passed to the new binary's smoke test (`--self-check`
    /// short-circuits before any of these take effect).
    restart_argv: Vec<String>,
    /// The release the operator confirmed to install, captured when the check
    /// found a newer version. Drives the download/verify/install pipeline.
    pending_update: Option<crate::updater::release::ReleaseInfo>,
    /// Version of the on-disk backup (`refbox-v*.bak`), if one exists. Shown on
    /// the Revert button so the operator sees which version they'd roll back to.
    update_backup_version: Option<crate::updater::version::Version>,
    /// Debug-only one-shot: when `UWH_PORTAL_SCRAMBLE_TOKEN` is set in a
    /// debug build, this starts `true` and is cleared the first time
    /// `set_current_event_id` is called with `Some(_)`. At that point
    /// the in-memory portal token is replaced with garbage so the next
    /// `verify_token` tick fails and the token-expired flow can be
    /// exercised end-to-end. The on-disk token is never touched.
    ///
    /// Compile-time gated to debug builds so the field, the env-var
    /// name string, and the `std::env::var` call are absent from
    /// release binaries.
    #[cfg(debug_assertions)]
    scramble_token_pending: bool,
}

#[derive(Debug)]
pub struct RefBoxAppFlags {
    pub config: Config,
    pub config_dir: std::path::PathBuf,
    pub serial_ports: Vec<SerialPortBuilder>,
    pub binary_port: u16,
    pub json_port: u16,
    pub sim_children: Vec<Child>,
    pub sim_spawn_config: crate::SimSpawnConfig,
    pub require_https: bool,
    pub fullscreen: bool,
    pub list_all_events: bool,
    pub force_power_controls: bool,
    pub install_path: Option<std::path::PathBuf>,
    pub restart_argv: Vec<String>,
    /// Set by `main()` when the startup safety net auto-reverted a failed update
    /// on this boot. Makes `new()` land on the Updates page with a one-time
    /// rollback notice instead of the normal main screen.
    pub show_rolled_back: bool,
}

#[derive(Debug, Clone)]
enum AppState {
    MainPage,
    TimeEdit(bool, Duration, Option<Duration>),
    ScoreEdit {
        scores: BlackWhiteBundle<u8>,
    },
    PenaltyOverview(BlackWhiteBundle<usize>),
    WarningOverview(BlackWhiteBundle<usize>),
    FoulOverview(OptColorBundle<usize>),
    KeypadPage(KeypadPage, u32),
    GameDetailsPage(bool),
    /// `foul_line` and `warning_line` are the lines at the top of the FOULS and
    /// WARNINGS boxes. Either can be past the last page (a new game empties the
    /// lists under them); `summary_page` clamps them.
    WarningsSummaryPage {
        foul_line: usize,
        warning_line: usize,
    },
    /// The Raspberry-Pi power page (Shut Down / Restart Pi / Restart Refbox).
    PowerPage,
    EditGameConfig(ConfigPage),
    // 3rd field: staged `single_half` choice, only meaningful for
    // LengthParameter::Half (the 2 Halves / 1 Period selector). Carried here so
    // it commits on Done and is discarded on Cancel, like the edited Duration.
    ParameterEditor(LengthParameter, Duration, bool),
    /// The LAST 10 SECONDS COUNTDOWN page, reached from App Options. Holds the
    /// two switches it stages: they reach the App page's edit on APPLY and are
    /// dropped on CANCEL, like a length editor's Duration.
    CountdownEditor {
        show_countdown: bool,
        audible_countdown: bool,
    },
    /// The SUDDEN DEATH page, reached from Game Options. Its staged choices
    /// reach the Game page's edit on APPLY and are dropped on CANCEL, like a
    /// length editor's Duration.
    SuddenDeathEditor(SuddenDeathEdit),
    ParameterList(ListableParameter, usize),
    ConfirmationPage(ConfirmationKind),
    /// The score-confirmation page. It holds no score of its own: every change goes to the
    /// engine at once, so whatever confirms the score confirms the one on the page.
    ConfirmScores,
    /// `scroll_index` is the current scroll offset into the detail-row
    /// list (see `make_scroll_list` in `shared_elements.rs`).
    PortalDetailPage {
        scroll_index: usize,
    },
    /// Shown when the operator taps a red stuck row or a yellow
    /// stats-pending row on the detail page.
    /// `discard_armed` is the two-tap confirmation state for the
    /// DISCARD button; it starts false and flips to true on the first
    /// DISCARD tap (the second tap, for the same item, confirms).
    PortalAttentionAction {
        item_id: ItemId,
        discard_armed: bool,
    },
    /// Shown when `config.mode == Mode::BeepTest`. The cadence engine and
    /// its snapshot live on the running app (`beep_test_tm` / `beep_test_snapshot`).
    BeepTestPage,
    /// BeepTest Settings hierarchy. Reached via the Settings button on the
    /// BeepTest main view. Mirrors the `EditGameConfig(ConfigPage)` pattern.
    BeepTestSettings(BeepTestConfigPage),
    Updates {
        state: crate::app::message::UpdateUiState,
        backup_available: bool,
    },
}

/// Sub-pages inside `AppState::BeepTestSettings`.
///
/// `Main` is the 2x2 landing page (Sound, Edit Levels, App Mode, Language).
/// App Mode is cycled directly on the landing (not its own sub-page).
/// `Sound`, `EditLevels`, `Language`, and `Buzzer` are dedicated BeepTest sub-pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeepTestConfigPage {
    Main,
    Sound,
    EditLevels,
    Language,
    Buzzer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ConfirmationKind {
    Error(String),
    UwhPortalLinkFailed(PortalTokenResponse),
    // Raised when the site's reply carried an access key this refbox cannot
    // put in a header. Not a `PortalTokenResponse` variant: the server never
    // says this, the refbox concludes it, and that type should keep meaning
    // "what the server replied".
    UwhPortalKeyUnusable,
    // The *FromApply variants are raised by per-page Apply on Game Options. They
    // commit only the Game slice and navigate back to settings (not out to MainPage).
    GameNumberChangedFromApply,
    GameConfigChangedFromApply(GameConfig),
    UwhPortalIncompleteFromApply,
    // Raised by per-page Apply on Game Options when the operator turns the portal
    // OFF mid-game. Switching to manual clears the loaded schedule and resets the
    // before-game clock to the nominal break; this confirms whether to end the
    // current game first or keep it running.
    SwitchToManualFromApply,
    // Raised when the operator changes Mode across the portal boundary (Hockey ↔
    // Rugby). Carries the current and proposed modes so the confirmation page can
    // describe what will change. Raised in apply_app_options (Task 9); rendered
    // in Task 7 view builder; committed via RestartAndApply handler (Task 8).
    //
    // `source` decides which of two messages is shown. A custom site keeps both
    // its address and its token across the restart, so telling that operator the
    // link will be disabled is simply untrue. Manual is grouped with Portal
    // deliberately: a dormant portal link note is still invalidated by the tenant
    // change, so the portal wording remains correct there.
    PortalTenantSwitch {
        from_mode: Mode,
        to_mode: Mode,
        source: GameSource,
    },
    // Raised when an Apply would point the refbox at a different site while a
    // game is in progress. Carries the page to return to, so the operator lands
    // back where they were with their edit still staged rather than being
    // thrown out of settings.
    SiteLockedByGame(ConfigPage),
    /// Raised when a source switch (a source-button tap, or an APPLY that moves
    /// the site or changes the source) would leave game results waiting to be
    /// sent. Not a refusal: the operator can go back, look at the waiting
    /// results, or switch anyway, which discards them. Carries the switch that
    /// was asked for, so SWITCH ANYWAY can carry it out and GO BACK knows where
    /// to return.
    ResultsWaiting(PendingSwitch),
    /// Linking was attempted while a game is in progress. Carries no page: the
    /// ACCESS TOKEN row lives only on the Game config page, so there is one
    /// place to return to.
    LinkLockedByGame,
    /// Raised by a source-button tap that would clear a fully linked game.
    /// Carries the destination source so the message can name it — the same
    /// sentence serves both directions — and so the affirmative knows where to
    /// switch to. Cancel changes nothing at all: the source buttons never leave
    /// a staged choice showing, so there is nothing to snap back.
    SourceSwitchClearsSelection(GameSource),
    /// Raised by RESTART on the Game info page while a game is in play. Carries
    /// nothing: the game to restart is whatever the engine is playing when the
    /// operator confirms, and that is re-read then rather than captured now,
    /// because the clock keeps running while this page is up and the game can
    /// end underneath it.
    RestartGame,
    /// Raised when a settings change that restarts the app (language, App
    /// Mode, an update install or revert) is asked for while a game is in
    /// progress. A refusal: restarting would lose the game. Carries the page to
    /// return to, so OK lands the operator back where they were.
    RestartLockedByGame(ConfigPage),
}

/// The kind of screen `state` shows: its type, never the values on it (see
/// `ScreenKind`). Every match here is exhaustive with no `_` arm, so a new
/// screen, keypad or confirmation does not compile until it is classified.
fn screen_kind(state: &AppState) -> ScreenKind {
    match state {
        AppState::MainPage => ScreenKind::MainPage,
        AppState::TimeEdit(..) => ScreenKind::TimeEdit,
        AppState::ScoreEdit { .. } => ScreenKind::ScoreEdit,
        AppState::PenaltyOverview(_) => ScreenKind::PenaltyOverview,
        AppState::WarningOverview(_) => ScreenKind::WarningOverview,
        AppState::FoulOverview(_) => ScreenKind::FoulOverview,
        AppState::KeypadPage(page, _) => ScreenKind::Keypad(match page {
            KeypadPage::AddScore { .. } => KeypadKind::AddScore,
            KeypadPage::Penalty(..) => KeypadKind::Penalty,
            KeypadPage::GameNumber(_) => KeypadKind::GameNumber,
            KeypadPage::TeamTimeouts(..) => KeypadKind::TeamTimeouts,
            KeypadPage::FoulAdd { .. } => KeypadKind::FoulAdd,
            KeypadPage::WarningAdd { .. } => KeypadKind::WarningAdd,
            KeypadPage::PortalLogin(..) => KeypadKind::PortalLogin,
        }),
        AppState::GameDetailsPage(_) => ScreenKind::GameDetailsPage,
        AppState::WarningsSummaryPage { .. } => ScreenKind::WarningsSummaryPage,
        AppState::PowerPage => ScreenKind::PowerPage,
        AppState::EditGameConfig(page) => ScreenKind::EditGameConfig(match page {
            ConfigPage::Main => ConfigPageKind::Main,
            ConfigPage::Game => ConfigPageKind::Game,
            ConfigPage::Sound => ConfigPageKind::Sound,
            ConfigPage::Display => ConfigPageKind::Display,
            ConfigPage::App => ConfigPageKind::App,
            ConfigPage::User => ConfigPageKind::User,
            ConfigPage::Remotes(..) => ConfigPageKind::Remotes,
            ConfigPage::Language => ConfigPageKind::Language,
            ConfigPage::Buzzer => ConfigPageKind::Buzzer,
            ConfigPage::CustomSite(_) => ConfigPageKind::CustomSite,
        }),
        AppState::ParameterEditor(param, ..) => ScreenKind::ParameterEditor(*param),
        AppState::CountdownEditor { .. } => ScreenKind::CountdownEditor,
        AppState::SuddenDeathEditor(_) => ScreenKind::SuddenDeathEditor,
        AppState::ParameterList(param, _) => ScreenKind::ParameterList(*param),
        AppState::ConfirmationPage(kind) => ScreenKind::Confirmation(match kind {
            ConfirmationKind::Error(_) => ConfirmationKindTag::Error,
            ConfirmationKind::UwhPortalLinkFailed(_) => ConfirmationKindTag::UwhPortalLinkFailed,
            ConfirmationKind::UwhPortalKeyUnusable => ConfirmationKindTag::UwhPortalKeyUnusable,
            ConfirmationKind::GameNumberChangedFromApply => {
                ConfirmationKindTag::GameNumberChangedFromApply
            }
            ConfirmationKind::GameConfigChangedFromApply(_) => {
                ConfirmationKindTag::GameConfigChangedFromApply
            }
            ConfirmationKind::UwhPortalIncompleteFromApply => {
                ConfirmationKindTag::UwhPortalIncompleteFromApply
            }
            ConfirmationKind::SwitchToManualFromApply => {
                ConfirmationKindTag::SwitchToManualFromApply
            }
            ConfirmationKind::PortalTenantSwitch { .. } => ConfirmationKindTag::PortalTenantSwitch,
            ConfirmationKind::SiteLockedByGame(_) => ConfirmationKindTag::SiteLockedByGame,
            ConfirmationKind::ResultsWaiting(_) => ConfirmationKindTag::ResultsWaiting,
            ConfirmationKind::LinkLockedByGame => ConfirmationKindTag::LinkLockedByGame,
            ConfirmationKind::SourceSwitchClearsSelection(_) => {
                ConfirmationKindTag::SourceSwitchClearsSelection
            }
            ConfirmationKind::RestartGame => ConfirmationKindTag::RestartGame,
            ConfirmationKind::RestartLockedByGame(_) => ConfirmationKindTag::RestartLockedByGame,
        }),
        AppState::ConfirmScores => ScreenKind::ConfirmScores,
        AppState::PortalDetailPage { .. } => ScreenKind::PortalDetailPage,
        AppState::PortalAttentionAction { .. } => ScreenKind::PortalAttentionAction,
        AppState::BeepTestPage => ScreenKind::BeepTestPage,
        AppState::BeepTestSettings(page) => ScreenKind::BeepTestSettings(*page),
        AppState::Updates { .. } => ScreenKind::Updates,
    }
}

/// Which of the two kinds of site an address belongs to. Decides which saved
/// credential is used: the operator's Portal login must never be sent to a
/// third-party site, which would hand that site a working Portal credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SiteKind {
    Portal,
    Custom,
}

/// Where the portal client points, resolved from the config.
///
/// One type, produced by one function ([`site_target`]), used both to build the
/// client and to decide whether an Apply repoints it. The SITE row shows the
/// committed address that this is derived from, so what the operator reads and
/// what the refbox talks to cannot drift apart — the drift this whole feature
/// exists to remove.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SiteTarget {
    kind: SiteKind,
    /// Base URL with no trailing slash — every request formats its path onto this.
    base_url: SiteAddress,
    /// `https_only` on the HTTP client. Fixed when the client is built, so a
    /// change here means building a new client rather than editing the old one.
    require_https: bool,
    /// The whole address this came from, which for a custom site includes the
    /// event. Carried so that comparing two targets asks "is this a different
    /// address?" rather than only "is this a different host?" — editing just
    /// the event in the URL must meet the same guards as editing the host.
    address: SiteAddress,
}

/// The site string the access-key store is published under. The live sender skips any frame
/// whose site differs from the store's, so the key store and the live frame must both take their
/// site from here -- byte for byte the same expression, never two that could drift apart.
fn published_site(target: &SiteTarget) -> String {
    target.base_url.expose().to_string()
}

/// The engine's snapshot, game-clock flag, live details and running stats, read together so a
/// live or stats frame never pairs a snapshot with values from a different moment. `None` for the
/// snapshot when the engine cannot produce one; the caller then falls back to the app's last
/// applied snapshot.
struct LiveEngineRead {
    snapshot: Option<GameSnapshot>,
    game_clock_running: bool,
    details: Option<LiveDetails>,
    running_stats: RunningStats,
}

impl LiveEngineRead {
    /// The snapshot to build the frame from, and the details that go with it. When this read gave
    /// no snapshot, `fallback` (the app's last applied one) is used and the details are dropped:
    /// they describe this read's moment, not the fallback's, so the v3 fields go out null.
    fn snapshot_and_details<'a>(
        &'a self,
        fallback: &'a GameSnapshot,
    ) -> (&'a GameSnapshot, Option<&'a LiveDetails>) {
        match &self.snapshot {
            Some(snapshot) => (snapshot, self.details.as_ref()),
            None => (fallback, None),
        }
    }

    /// This read's running stats, or `None` when it gave no snapshot. `None` means "no new stats
    /// frame": the caller leaves the stats channel as it was (see [`refresh_stats_frame`]).
    fn fresh_stats(&self) -> Option<&RunningStats> {
        self.snapshot.as_ref().map(|_| &self.running_stats)
    }
}

/// One read of the engine for a live frame, every value at the same `now` under the caller's one
/// lock.
///
/// `generate_snapshot`'s only side effect is clearing an expired recent goal, which every tick
/// does anyway; `live_details` applies the same recent-goal rule, so the order of the reads does
/// not matter. The snapshot is used for the frame only, never applied to the app's own.
fn live_engine_read(tm: &mut TournamentManager, now: Instant) -> LiveEngineRead {
    LiveEngineRead {
        snapshot: tm.generate_snapshot(now),
        game_clock_running: tm.game_clock_running(),
        details: tm.live_details(now),
        running_stats: tm.running_stats(),
    }
}

/// Everything [`live_frame`] needs, gathered from the app's state. Pure, so the decision can be
/// tested without building the whole app.
fn live_inputs<'a>(
    config: &Config,
    source: GameSource,
    site: &'a str,
    event: Option<&'a EventId>,
    snapshot: &'a GameSnapshot,
    game_clock_running: bool,
    details: Option<&'a LiveDetails>,
) -> LiveInputs<'a> {
    LiveInputs {
        stored_enabled: config.live_updates,
        mode: config.mode,
        source,
        site,
        event,
        snapshot,
        game_clock_running,
        details,
    }
}

/// The live frame for `inputs`, or `None` when the client's site does not serve the current
/// source -- the guard the fetch paths use. Without it, a Portal source with the client still on a
/// custom site would send the custom site the Portal event's id and that site's key.
fn live_frame_for_site(kind: SiteKind, inputs: &LiveInputs) -> Option<LiveFrame> {
    if !site_serves(kind, inputs.source) {
        return None;
    }
    live_frame(inputs)
}

/// The stats frame for `inputs`, or `None` when the client's site does not serve the current
/// source -- the same guard as [`live_frame_for_site`], for the same reason.
fn stats_frame_for_site(
    kind: SiteKind,
    inputs: &LiveInputs,
    stats: &RunningStats,
) -> Option<StatsFrame> {
    if !site_serves(kind, inputs.source) {
        return None;
    }
    stats_frame(inputs, Some(stats))
}

/// Hand `frame` to the stats sender only when it is a different list (or appears or goes away),
/// compared by [`StatsFrame::same_list`], never `==`: the body's `occurredOn` times differ on
/// every build, and waking the sender for them would hit a failing portal on every message
/// instead of every retry. Returns whether anything changed.
fn publish_stats_frame(tx: &watch::Sender<Option<StatsFrame>>, frame: Option<StatsFrame>) -> bool {
    tx.send_if_modified(|current| {
        let same = match (current.as_ref(), frame.as_ref()) {
            (None, None) => true,
            (Some(old), Some(new)) => old.same_list(new),
            _ => false,
        };
        if same {
            false
        } else {
            *current = frame;
            true
        }
    })
}

/// Bring the stats channel up to date from one engine read. `stats` is `None` when that read gave
/// no fresh snapshot: the channel is then left exactly as it was, because publishing `None` would
/// clear the sender's accepted list and drop a pending retry. Returns whether anything changed.
fn refresh_stats_frame(
    tx: &watch::Sender<Option<StatsFrame>>,
    kind: SiteKind,
    inputs: &LiveInputs,
    stats: Option<&RunningStats>,
) -> bool {
    let Some(stats) = stats else {
        return false;
    };
    publish_stats_frame(tx, stats_frame_for_site(kind, inputs, stats))
}

/// Hand `frame` to the live sender only when it differs from the one already there, so an
/// unchanged frame never wakes it. Returns whether anything changed.
fn publish_live_frame(tx: &watch::Sender<Option<LiveFrame>>, frame: Option<LiveFrame>) -> bool {
    tx.send_if_modified(|current| {
        if *current == frame {
            false
        } else {
            *current = frame;
            true
        }
    })
}

/// Start the live sender when there is a portal client to send with. On a degraded start there
/// is none: no sender runs, and the frames the app still publishes go nowhere.
fn spawn_live_sender_if_client(
    client: Option<&SharedUwhPortalClient>,
    keys: &SharedAccessKeys,
    frames: watch::Receiver<Option<LiveFrame>>,
) -> Option<tokio::task::JoinHandle<()>> {
    let client = client?;
    Some(spawn_live_sender(
        frames,
        Arc::clone(client),
        Arc::clone(keys),
        LIVE_TIMING,
    ))
}

/// Start the stats sender when there is a portal client to send with. On a degraded start there
/// is none: no sender runs, as for [`spawn_live_sender_if_client`].
fn spawn_stats_sender_if_client(
    client: Option<&SharedUwhPortalClient>,
    keys: &SharedAccessKeys,
    frames: watch::Receiver<Option<StatsFrame>>,
) -> Option<tokio::task::JoinHandle<()>> {
    let client = client?;
    Some(spawn_stats_sender(
        frames,
        Arc::clone(client),
        Arc::clone(keys),
        STATS_TIMING,
    ))
}

/// What the game feed publishes as the site the refbox is using, or `None` when there is nothing
/// safe to publish.
///
/// Extracted for the same reason as the log lines, and with more at stake: this feed is
/// unauthenticated and bound to every interface, so a credential published here reaches every
/// device on the pool LAN rather than a file on one Pi. Reaching for `expose()` at the call site
/// used to leave every test green.
fn published_site_address(site: &SiteTarget) -> Option<String> {
    custom_site::strip_credentials(site.base_url.expose())
}

/// The line logged when the HTTP client cannot be built for a site.
fn client_start_failure_log_line(site: &SiteTarget, error: &impl std::fmt::Display) -> String {
    format!("Failed to start the client for {}: {error}", site.base_url)
}

/// The line logged when there is no client to point at a new site.
fn no_client_log_line(site: &SiteTarget) -> String {
    format!(
        "Cannot point the refbox at {}: no client was started",
        site.base_url
    )
}

/// The line logged when the refbox is pointed at a site.
///
/// Built here rather than inline at the log site so that the test which pins it against
/// credentials exercises the real thing. Written inline, that test could only assert about its own
/// copy of the message, and someone reaching for `expose()` here would leave it green.
///
/// Logs the whole address, not just the host: a custom site and the developer override can share a
/// host, and "which site am I on?" is the first question asked of this line.
fn repoint_log_line(target: &SiteTarget) -> String {
    let kind = match target.kind {
        SiteKind::Portal => "portal",
        SiteKind::Custom => "custom site",
    };
    format!("Pointing the refbox at the {kind}: {}", target.address)
}

/// How a login attempt names the site it went to.
///
/// `portal_name_for_mode` answers a different question — which sport's portal this build is
/// configured for — so on a custom site it labels the exchange "UWH Portal", and in BeepTest mode
/// it labels it nothing at all. On this path that is wrong twice over: what is being logged is a
/// credential exchange, and attributing one site's credential to another is the exact fault the
/// site stamp exists to prevent.
///
/// Deliberately carries no address. `repoint_log_line` can afford one because it is pinned by a
/// test against credential leakage; here the kind is enough to tell a Portal login from a
/// custom-site one, and the address is already logged when the refbox is pointed at the site.
fn login_site_name(kind: SiteKind, mode: Mode) -> String {
    match kind {
        SiteKind::Custom => "the custom site".to_string(),
        SiteKind::Portal => match portal_name_for_mode(mode) {
            "" => "the portal".to_string(),
            name => format!("the {name} Portal"),
        },
    }
}

/// The page the app opens on. BeepTest mode boots straight into the beep-test
/// screen; Hockey and Rugby modes open on the main page.
fn home_page(mode: Mode) -> AppState {
    match mode {
        Mode::BeepTest => AppState::BeepTestPage,
        Mode::Hockey6V6 | Mode::Hockey3V3 | Mode::Rugby => AppState::MainPage,
    }
}

/// File a login answer's access key against the site and event it was issued to.
///
/// Returns `false` when the answer is stale — the refbox has moved to another site since the login
/// went out — in which case nothing is written.
///
/// The `RecvPortalToken` handler already drops a stale answer whole, before reading it, so in
/// normal flow this check never fires. It is here anyway, on purpose: this is the single line that
/// puts one site's credential into the config, and re-checking at the point of the write means a
/// later edit that moves or loses the handler's guard cannot silently reopen the leak. Extracted
/// rather than written inline for the same reason `repoint_log_line` is a function — so the test
/// exercises the real decision and not a copy of it.
fn file_login_key(
    config: &mut Config,
    site: &str,
    event: &EventId,
    issued_at: u64,
    now: u64,
    token: String,
) -> bool {
    if !reply_is_current(issued_at, now) {
        return false;
    }
    config.store_access_key(site, event, token);
    true
}

/// A client for `target` carrying the key filed for `event`, or carrying none when no key is held.
///
/// Deliberately not the shared client. The background health probe and the result-upload queue
/// hold a clone of that one (`UwhPortalIo::new(Arc::clone(client), ..)`) and both assume its key
/// belongs to the *linked* event. A foreground fetch for a different event -- the one being
/// drafted in the settings editor -- must not borrow theirs and put it back: review on 2026-09-04
/// showed that clearing the shared key from the event picker made the background probe report a
/// false "login expired", and sent queued uploads out uncredentialed for as long as the picker was
/// open.
///
/// Builds a fresh client per call, which is affordable because the callers are operator actions --
/// picking an event, logging in, refreshing -- and retries at least 15 s apart.
fn client_for_event(
    target: &SiteTarget,
    config: &Config,
    event: &EventId,
) -> Option<UwhPortalClient> {
    let Some(key) = config.access_key_for(target.base_url.expose(), event) else {
        // No key for this event, so no request. A token-less client would send the privileged
        // fetch with no Authorization header: refused by a strict site, and *accepted* by a
        // permissive one, which is worse -- it would answer as though the refbox were entitled
        // to data it has never authenticated for.
        // Info, not warn: no key yet is the ordinary state of every event before its first
        // login, and a warning per event picked would dilute the level in a support log.
        info!(
            "No access key held for {}; not fetching against it",
            event.full()
        );
        return None;
    };
    let mut client = build_site_client(target)?;
    {
        if let Err(why) = client.set_token(key) {
            // Only reachable from a hand-edited settings file. No client at all, rather than one
            // carrying nothing: the callers treat `None` as "cannot ask", while a token-less
            // client would send the privileged fetch and the token check unauthenticated -- and a
            // permissive site answering `200` to that check paints the row green over no
            // credential whatsoever.
            warn!("A saved access key cannot be sent, so no request will be made: {why}");
            return None;
        }
    }
    Some(client)
}

/// The key filed for one specific event, or `None` when none is held for it.
fn key_for_event<'a>(config: &'a Config, site: &str, event: &EventId) -> Option<&'a str> {
    config.access_key_for(site, event)
}

/// The line logged when a saved custom-site address cannot be used, and what follows from it.
///
/// Names the reason, never the address. The address is the one value that cannot be shown safely
/// here -- it is exactly the string that failed to parse, and an unparsed string cannot be shown
/// to be free of a password; see `custom_site`. The reason is also the more useful half: it says
/// what to fix, rather than handing back a string that already looked right to whoever typed it.
///
/// Both callers share it so neither can drift, and so the test that pins the message exercises the
/// real thing. Written inline, a test could only assert about its own copy, and someone reaching
/// for the address at either site would leave it green.
fn unusable_saved_address_log_line(
    reason: custom_site::CustomSiteError,
    consequence: &str,
) -> String {
    format!("Saved custom site address is not usable ({reason:?}); {consequence}")
}

/// The site `source` calls for, or `None` when it asks for no change.
///
/// `Manual` returns `None` deliberately: with manual games nothing is fetched,
/// but results already queued must keep going to the site they were queued for
/// rather than following the operator back to the built-in portal.
///
/// `Custom` returns `None` when the saved address is empty or unusable, which
/// leaves the client where it is instead of pointing it at nothing.
fn site_target(
    source: GameSource,
    mode: Mode,
    custom_site: &CustomSite,
    portal_require_https: bool,
) -> Option<SiteTarget> {
    match source {
        GameSource::Manual => None,
        GameSource::Portal => Some(portal_target(mode, portal_require_https)),
        GameSource::Custom => {
            custom_site::parse_custom_site(&custom_site.url)
                .ok()
                .map(|parsed| SiteTarget {
                    kind: SiteKind::Custom,
                    // TLS follows the scheme the operator typed, which is what
                    // lets a plain-http site work without the `--allow-http`
                    // launch flag. Mirrors schedule-processor/src/main.rs:63.
                    require_https: parsed.base_url.starts_with("https://"),
                    base_url: parsed.base_url.into(),
                    address: custom_site.url.trim().to_string().into(),
                })
        }
    }
}

/// Whether a client pointed at `kind` can answer for `source`.
///
/// The live client follows the *committed* source, while the editor previews the
/// *staged* one, so the two disagree for as long as a source change sits
/// unapplied. Fetching during that window sends one site's event id to the
/// other — a portal event asked of the operator's own server, or the reverse.
/// The APPLY that repoints the client is what closes the gap; until then the
/// fetch simply does not happen.
fn site_serves(kind: SiteKind, source: GameSource) -> bool {
    match (kind, source) {
        (SiteKind::Portal, GameSource::Portal) => true,
        (SiteKind::Custom, GameSource::Custom) => true,
        // Manual fetches nothing, so no site serves it.
        (_, GameSource::Manual)
        | (SiteKind::Portal, GameSource::Custom)
        | (SiteKind::Custom, GameSource::Portal) => false,
    }
}

/// The source switch the results-waiting warning is holding back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingSwitch {
    /// A source-button tap on Game Options, towards this source.
    Tap(GameSource),
    /// An APPLY on this Settings page.
    Apply(ConfigPage),
}

impl PendingSwitch {
    /// The Settings page the operator came from, and returns to.
    fn return_page(self) -> ConfigPage {
        match self {
            // The source buttons live on the Game page.
            PendingSwitch::Tap(_) => ConfigPage::Game,
            PendingSwitch::Apply(page) => page,
        }
    }
}

/// What an APPLY that might switch the source or site must do first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApplyGuard {
    /// A game is in progress and the APPLY would move the site. Refuse.
    RefusedByGame,
    /// Results are waiting to be sent. Warn, and let the operator decide.
    WarnResultsWaiting,
    /// Nothing is at stake. Apply.
    Proceed,
}

/// Decide what an APPLY does before anything is committed.
///
/// Pure, for the same reason `source_tap_outcome` is: the message loop has no
/// test harness in this crate.
///
/// `moves_site` is whether the APPLY repoints the refbox (or commits CUSTOM
/// from the SITE editor); `changes_source` is whether it changes the committed
/// source at all, which includes MANUAL GAMES, a switch that moves no site.
///
/// The game refusal applies only to a site move. A game in progress, not
/// merely a running clock: between games the clock counts down to the next
/// game and is running by default, which is exactly when an operator sets the
/// source up. This matches the rule the game-config and switch-to-manual gates
/// already use.
///
/// This refusal carries more than its own message. `apply_game_options`
/// returns early — before the repoint block in `ApplyConfigPage` ever runs —
/// on three confirmations that each require exactly this condition:
/// `GameConfigChangedFromApply`, `GameNumberChangedFromApply` and
/// `SwitchToManualFromApply`. Refusing here is the only thing keeping a
/// pending repoint from reaching them. Allowing a site change during a game,
/// even behind a confirmation, means repointing on those paths too, or the new
/// source is committed and the client never moves.
///
/// A mid-game MANUAL GAMES APPLY moves no site, so it is not refused here: it
/// is warned about if results wait, and otherwise reaches
/// `SwitchToManualFromApply` as before.
fn apply_guard(
    moves_site: bool,
    changes_source: bool,
    game_in_progress: bool,
    results_queued: bool,
) -> ApplyGuard {
    if moves_site && game_in_progress {
        ApplyGuard::RefusedByGame
    } else if (moves_site || changes_source) && results_queued {
        ApplyGuard::WarnResultsWaiting
    } else {
        ApplyGuard::Proceed
    }
}

/// Whether a change that restarts the app must be refused. True whenever a
/// game is in progress — any period but between games — because the app keeps
/// no live game across a restart, so restarting would lose it.
fn restart_locked_by_game(period: GamePeriod) -> bool {
    period != GamePeriod::BetweenGames
}

/// Whether an APPLY on `page` must be rejected for an unusable SITE address.
/// True only on the SITE editor, with an address `parse_custom_site` refuses.
fn apply_rejects_address(page: ConfigPage, url: &str) -> bool {
    matches!(page, ConfigPage::CustomSite(_)) && custom_site::parse_custom_site(url).is_err()
}

/// Whether the address on the SITE editor is the site already in use, so that
/// an APPLY there would change nothing and the button may read DONE.
///
/// False whenever APPLY still has work to do on an unedited address: coming
/// back from MANUAL, after the event was cleared, or when the address is
/// unusable and APPLY is what says so. `source` is the live one. The event is
/// asked of both sides: tapping MANUAL GAMES on and off again clears only the
/// staged one. DONE would then be wrong, though APPLY does not restore it either.
fn custom_site_in_use(
    source: GameSource,
    live_event: Option<&EventId>,
    staged_event: Option<&EventId>,
    site_moves: bool,
    committed_url: &str,
    edited_url: &str,
) -> bool {
    source == GameSource::Custom
        && live_event.is_some()
        && staged_event == live_event
        && !site_moves
        && committed_url == edited_url
        && custom_site::parse_custom_site(edited_url).is_ok()
}

/// The game number to store when the Game Number page is applied. 0 on that page
/// means no number, so the stored one is kept as it is: a blank stays blank.
fn game_number_after_edit(num: u32, stored: &str) -> GameNumber {
    if num == 0 {
        stored.to_string()
    } else {
        num.to_string()
    }
}

/// The number the GAME tile stands for right now: the next game's between games,
/// the running game's otherwise.
fn live_game_number(tm: &TournamentManager) -> GameNumber {
    if tm.current_period() == GamePeriod::BetweenGames {
        tm.next_game_number()
    } else {
        tm.game_number()
    }
}

/// The number an APPLY in manual games stores: the staged one, or the one in use
/// when nothing is staged, so a number nobody typed is never wiped.
fn staged_or_live_number(staged: &str, live: &str) -> GameNumber {
    if staged.is_empty() {
        live.to_string()
    } else {
        staged.to_string()
    }
}

/// Hand the number typed while switching to manual games to the engine. Between
/// games it names the next game; during a game it renames the running one. Blank
/// means nothing was typed, and changes nothing.
///
/// The period is read here, not passed in: a game can end by itself while the
/// KEEP GAME question is up, and the number then belongs to the next game.
fn use_manual_number(tm: &mut TournamentManager, typed: &str) {
    if typed.is_empty() {
        return;
    }
    if tm.current_period() == GamePeriod::BetweenGames {
        tm.set_next_game(NextGameInfo {
            number: typed.to_string(),
            timing: None,
            start_time: None,
        });
    } else {
        tm.set_game_number(typed);
    }
}

/// The page the portal detail page goes back to, where that is not the main page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PortalDetailReturn {
    /// Opened by SEE QUEUED RESULTS on the results-waiting warning: the Settings page the
    /// operator was switching from.
    Settings(ConfigPage),
    /// Opened while the score was being confirmed.
    ConfirmScores,
}

/// Where closing the portal detail page lands: back on the page it was opened from, or the
/// main page otherwise. The score-confirmation page only while `confirm_open`: once the score
/// is confirmed there is nothing left to do there.
fn portal_detail_close_target(ret: Option<PortalDetailReturn>, confirm_open: bool) -> AppState {
    match ret {
        Some(PortalDetailReturn::Settings(page)) => AppState::EditGameConfig(page),
        Some(PortalDetailReturn::ConfirmScores) if confirm_open => AppState::ConfirmScores,
        Some(PortalDetailReturn::ConfirmScores) | None => AppState::MainPage,
    }
}

/// Where leaving a page that can be open without Settings lands: back on
/// `page` while Settings is open, or on the page the app opens on otherwise.
/// The startup rollback notice opens the Updates page on its own, and a
/// Settings page cannot be drawn without the Settings edit copy.
fn settings_page_or_home(page: ConfigPage, settings_open: bool, mode: Mode) -> AppState {
    if settings_open {
        AppState::EditGameConfig(page)
    } else {
        home_page(mode)
    }
}

/// Where Back on the Power page lands: the main Settings page it is opened
/// from, or the main page if no Settings edit copy exists. Leaving the copy
/// behind made the app act as if Settings were still open.
fn power_page_close_target(settings_open: bool) -> AppState {
    if settings_open {
        AppState::EditGameConfig(ConfigPage::Main)
    } else {
        AppState::MainPage
    }
}

/// What `portal_detail_return` becomes when the Portal tile opens the detail
/// page from `state`.
///
/// The tile is drawn on the results-waiting warning and on the two portal
/// pages SEE QUEUED RESULTS leads to, so a tap there must not drop the switch
/// the warning is holding back: closing the detail page goes back to the
/// warning's Settings page, with the staged edits intact. From the warning
/// that is the page it came from; from the detail or attention page it is
/// whatever was already recorded.
///
/// From the score-confirmation page, or the add-goal page it opens, the operator
/// comes back to the score-confirmation page: it is the only place the score can
/// still be fixed. From anywhere else the tile returns to the main page, as it
/// always has.
fn portal_detail_return_on_open(
    state: &AppState,
    current: Option<PortalDetailReturn>,
) -> Option<PortalDetailReturn> {
    match state {
        AppState::ConfirmationPage(ConfirmationKind::ResultsWaiting(pending)) => {
            Some(PortalDetailReturn::Settings(pending.return_page()))
        }
        AppState::ConfirmScores
        | AppState::KeypadPage(
            KeypadPage::AddScore {
                confirming: true, ..
            },
            _,
        ) => Some(PortalDetailReturn::ConfirmScores),
        AppState::PortalDetailPage { .. } | AppState::PortalAttentionAction { .. } => current,
        _ => None,
    }
}

/// What tapping one of the two source buttons on Game Options does.
///
/// Pure, and separate from the handler that acts on it, because the settings
/// screens and the message loop have no test harness in this crate: this is the
/// only part of the tap that can be pinned by a test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SourceTapOutcome {
    /// A game is in progress. Refuse, and say so.
    RefusedByGame,
    /// Results are queued and unsent. Warn that switching discards them.
    WarnResultsWaiting,
    /// A fully linked game would be cleared. Ask before doing it.
    Confirm,
    /// Nothing is at stake — move now, with no screen in between.
    SwitchNow,
}

/// Decide what a source-button tap does.
///
/// The game refusal outranks everything else: it stops the refbox being
/// pointed away from a site a running game still depends on, and nothing makes
/// that safe. The results-waiting warning comes next, and outranks the
/// fully-linked confirmation. They are the same two conditions `apply_guard`
/// applies to an APPLY that would repoint the client; the tap is another way
/// to reach the same move, so it asks the same questions.
///
/// `fully_linked` is judged on what is *displayed* — the staged values in the
/// settings editor — not on what is committed. The two are identical unless the
/// operator has picked something and not yet applied it, and in that case the
/// displayed selection is what they would lose.
/// The source a site-scoped reply (`RecvSchedule`, `RecvTeamsList`)
/// should resolve against.
///
/// The COMMITTED source, with one exception: when that is `Manual`.
/// `site_serves` answers false for Manual against every site, so a request is
/// never issued FOR Manual — which means a reply arriving while Manual is
/// committed must belong to the remote the operator has staged and is picking
/// against. Resolving it against `Manual` instead discards it, and because
/// `EventStore::get_mut(Manual, _)` is unconditionally `None` that discard is
/// silent: COURT and GAME simply never fill and APPLY never lights.
///
/// Deliberately NOT the staged source in general. On a remote-to-remote stage
/// the reply still belongs to the committed source, and resolving it against
/// the staged one would file the departed site's data under the new one — the
/// leak the per-source store exists to prevent.
///
/// A different question from the site-generation guard: `reply_is_current` decides whether a
/// reply is accepted; this decides which bucket it lands in. `switch_to_source` commits the
/// source first, and the client may then not move at all — either `target_after_apply` answers
/// `None` so `repoint_client` is never called (a custom site with no usable address saved), or
/// `repoint_client` returns early itself (no client at all in degraded mode, or
/// `build_site_client` fails). Any of those leaves the source moved while the generation is
/// unchanged, so an in-flight reply is filed under the new source. Needs a colliding stale
/// entry there to do harm. Narrow, and deliberately not closed here.
fn reply_source(committed: GameSource, staged: Option<GameSource>) -> GameSource {
    if committed == GameSource::Manual {
        staged.unwrap_or(committed)
    } else {
        committed
    }
}

/// Whether a site-scoped reply still belongs to the site the refbox is on.
///
/// Every request that goes to a *site* reads `site_generation` as it is issued
/// and carries that value on its reply; `repoint_client` bumps the counter when
/// it moves the client. Equal means the refbox has not moved since; anything
/// else means the answer came from a site it has left, and applying it would
/// attribute one site's data to another.
///
/// Why a counter and not the site address: an address would let
/// `portal -> custom -> portal` accept a reply issued on the first portal
/// visit, because the address matches again. That reply is *correct* data, so
/// an address is strictly more precise — but it costs a heap `String` on every
/// one of the dozens of messages an event fires, and the cost of rejecting it
/// is one wasted fetch (a fresh fetch always follows a switch), not a wrong
/// answer. Erring toward dropping is the right default for a guard whose whole
/// purpose is to refuse data of uncertain origin. This is a deliberate
/// trade-off, not an oversight.
fn reply_is_current(issued_at: u64, now: u64) -> bool {
    issued_at == now
}

/// What to do with a schedule reply as it arrives.
///
/// A stale reply (fetched from a site the operator has since left) is discarded even
/// while TIME EDIT is open, so it can never replace a current reply already held. A
/// current reply is held while TIME EDIT is open and replayed through every check when
/// the page closes; otherwise it is acted on at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScheduleReplyAction {
    Discard,
    Hold,
    Act,
}

fn schedule_reply_action(
    in_time_edit: bool,
    issued_at: u64,
    site_generation: u64,
) -> ScheduleReplyAction {
    if !reply_is_current(issued_at, site_generation) {
        ScheduleReplyAction::Discard
    } else if in_time_edit {
        ScheduleReplyAction::Hold
    } else {
        ScheduleReplyAction::Act
    }
}

/// Whether closing Settings must act on the schedule already loaded. One that arrives
/// while Settings is open is stored but leaves the next game alone, so that game is
/// still waiting for its start time and timing.
fn schedule_waits_on_settings(
    arrived_in_settings: bool,
    schedule_loaded: bool,
    period: GamePeriod,
) -> bool {
    arrived_in_settings && schedule_loaded && period == GamePeriod::BetweenGames
}

/// Which clock values a TIME EDIT that closes after a held schedule reply must still
/// set, as (game clock, timeout clock).
///
/// Only what the operator changed: the held reply is acted on first and may have moved
/// the clock (a revived court starts its break), and re-applying a value the operator
/// never touched would undo that. CANCEL sets nothing. `old` is the pair captured when
/// the page opened (`time_edit_old`), which a timeout ended on the page may have moved.
fn time_edit_changes(
    canceled: bool,
    old: (Duration, Option<Duration>),
    new: (Duration, Option<Duration>),
) -> (Option<Duration>, Option<Duration>) {
    if canceled {
        return (None, None);
    }
    let game = (new.0 != old.0).then_some(new.0);
    let timeout = if new.1 != old.1 { new.1 } else { None };
    (game, timeout)
}

/// Whether a message that took the operator off the TIME EDIT page by some route other
/// than APPLY or CANCEL must resume the clock.
///
/// TIME EDIT is a pause (PO ruling 2026-11-05): opening it stops every clock, and only
/// APPLY and CANCEL restarted it, so a side route (the Portal health tile, a late Portal
/// login reply) used to leave a running game frozen. Such a route acts like CANCEL: the
/// clock resumes if it was running when the page opened. Never when APPLY or CANCEL
/// closed it (they resume it themselves, and a refused start on a parked court must not
/// be tried twice), when it is already running, or while a score confirmation is
/// pending (the confirm flow owns the clock then).
fn side_exit_resumes_clock(
    was_running: bool,
    closed_by_apply_or_cancel: bool,
    clock_running: bool,
    confirm_pause_pending: bool,
) -> bool {
    was_running && !closed_by_apply_or_cancel && !clock_running && !confirm_pause_pending
}

/// What an App-page APPLY should do with the committed event / court / schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkCommit {
    /// Commit the staged selection: it belongs to the source being applied.
    Staged,
    /// Clear the committed link — going manual means there is no link.
    Clear,
    /// Leave the committed link exactly as it is.
    Leave,
}

/// Decide it. The `Leave` arm is the one that matters: it used to be `Clear`,
/// which destroyed a restored link whenever the portal event list had not
/// loaded, because `owns` is a store lookup and answers false for a perfectly
/// good saved event. Declining to commit keeps an unowned selection out of the
/// committed state just as effectively, without destroying a correct one.
fn link_commit(selection_owned: bool, applied_source: GameSource) -> LinkCommit {
    if selection_owned {
        LinkCommit::Staged
    } else if applied_source == GameSource::Manual {
        LinkCommit::Clear
    } else {
        LinkCommit::Leave
    }
}

fn source_tap_outcome(
    game_in_progress: bool,
    results_queued: bool,
    fully_linked: bool,
) -> SourceTapOutcome {
    if game_in_progress {
        SourceTapOutcome::RefusedByGame
    } else if results_queued {
        SourceTapOutcome::WarnResultsWaiting
    } else if fully_linked {
        SourceTapOutcome::Confirm
    } else {
        SourceTapOutcome::SwitchNow
    }
}

/// Whether the Portal tile is drawn. On a remote source it follows the linked
/// event, as before. On MANUAL it appears only while results are still waiting
/// to be sent, so the operator can open the waiting-results page and discard
/// them (ruling 2026-11-06). Never in Beep Test: the pages the tile leads to
/// are game pages, and that mode has no way back from them.
fn portal_tile_shown(
    mode: Mode,
    uses_remote: bool,
    event_linked: bool,
    results_waiting: bool,
) -> bool {
    if mode == Mode::BeepTest {
        false
    } else if uses_remote {
        event_linked
    } else {
        results_waiting
    }
}

/// What tapping a row on the portal detail page does.
///
/// Pure, and separate from the handler that acts on it, for the same reason
/// as `SourceTapOutcome`: the message loop has no test harness in this crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PortalRowTapOutcome {
    /// Open the Retry / Discard attention page for the item.
    OpenAttention,
    /// Young score-pending item: retry it now, with no page in between.
    RetryNow,
}

/// Decide what a portal detail row tap does. A stuck item and a
/// stats-pending item both open the attention page, so either can be
/// discarded; only a young score-pending item retries on the spot.
fn portal_row_tap_outcome(stuck: bool, stats_pending: bool) -> PortalRowTapOutcome {
    if stuck || stats_pending {
        PortalRowTapOutcome::OpenAttention
    } else {
        PortalRowTapOutcome::RetryNow
    }
}

/// What the Retry button on the attention page does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AttentionRetry {
    /// The score was already accepted: send the stats once, nothing else.
    StatsOnly,
    /// The score was not accepted: resubmit it with `force` set.
    ForceScore,
}

/// Decide what Retry on the attention page does for an item.
fn attention_retry(stats_pending: bool) -> AttentionRetry {
    if stats_pending {
        AttentionRetry::StatsOnly
    } else {
        AttentionRetry::ForceScore
    }
}

/// The built-in portal's address for `mode`, honouring the developer override
/// environment variable.
///
/// The override is deliberately consulted only here, never for a custom site:
/// there the operator has typed an address, and quietly sending the requests
/// somewhere else is exactly the failure the source picker removes.
fn portal_target(mode: Mode, require_https: bool) -> SiteTarget {
    // BeepTest reuses the UWH defaults: the client is built during startup in
    // every mode, but the BeepTest UI never makes a portal call, so it sits idle.
    let (default_url, override_var) = match mode {
        Mode::Rugby => ("https://api.uwrportal.com", "UWR_PORTAL_URL_OVERRIDE"),
        Mode::Hockey6V6 | Mode::Hockey3V3 | Mode::BeepTest => {
            ("https://api.uwhportal.com", "UWH_PORTAL_URL_OVERRIDE")
        }
    };
    let url_override = std::env::var(override_var).ok();
    let base_url = url_override
        .as_deref()
        .unwrap_or(default_url)
        .trim_end_matches('/')
        .to_string();
    let address: SiteAddress = base_url.clone().into();
    if url_override.is_some() {
        // Formatted through the address rather than a free redaction helper, so that printing one
        // has exactly one route and a future log line cannot quietly take a plainer one.
        info!(
            "{override_var} active for {} Portal: using {address}",
            portal_name_for_mode(mode)
        );
    }
    SiteTarget {
        kind: SiteKind::Portal,
        address,
        base_url: base_url.into(),
        require_https,
    }
}

/// The message to log when `target` names an address that `https_only` will
/// refuse, or `None` when nothing will be refused.
///
/// `https_only` does not fail when the client is built — it rejects each
/// request inside `reqwest`, which reports it as `builder error for url (...)`.
/// That wording names neither the cause nor the remedy, and it reappears on
/// every call: the periodic health check, the event-list fetch, every upload.
/// Saying it once here, where the address is chosen, explains all of them —
/// and this is the only place that knows both halves of the conflict, the
/// address and the policy.
///
/// Deliberately only reports: the refusal itself is the intended behaviour of
/// the `--allow-http` flag, and the client is still built so that pointing the
/// refbox at a workable site later (a plain-http custom site, say) keeps
/// working without a restart.
fn https_policy_conflict(target: &SiteTarget) -> Option<String> {
    // Compared without case because a URL scheme is case-insensitive and
    // `reqwest` lowercases it before its own check: `HTTPS://…` works fine, so
    // matching it case-sensitively here would log "will all fail" over an
    // address that in fact succeeds.
    let is_https = target
        .base_url
        .expose()
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"));
    (target.require_https && !is_https).then(|| {
        format!(
            "Portal requests to {} will all fail: the address is not https and this refbox \
             requires https. Restart with --allow-http to use a plain-http address.",
            target.base_url
        )
    })
}

/// Build a client for `target`. Carries no credential -- see `client_for_event`.
///
/// `None` when the client cannot be built at all, which leaves the refbox in
/// its existing degraded mode (red indicator, nothing sent) rather than holding
/// a client pointed somewhere unintended.
fn build_site_client(target: &SiteTarget) -> Option<UwhPortalClient> {
    // No key here on purpose. Keys are filed per (site, event) and no event is named at this
    // point, so whoever needs a credential attaches it: `client_for_event` for a foreground
    // fetch, and the background task per call from the published store.
    let token = None;
    if let Some(msg) = https_policy_conflict(target) {
        error!("{msg}");
    }
    match UwhPortalClient::new(
        target.base_url.expose(),
        token,
        target.require_https,
        REQUEST_TIMEOUT,
    ) {
        Ok(c) => Some(c),
        Err(e) => {
            error!("{}", client_start_failure_log_line(target, &e));
            None
        }
    }
}

// PageEntrySnapshot is a singleton — `RefBoxApp.page_entry_snapshot` holds at most
// one variant at a time. The variant-size disparity from inline `Schedule` doesn't
// compound, so boxing fields purely to satisfy `large_enum_variant` is not worth the
// cascading churn through capture/revert/page_has_changes/apply.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PageEntrySnapshot {
    Game {
        config: GameConfig,
        game_number: GameNumber,
        courts: u8,
        source: GameSource,
        current_event_id: Option<EventId>,
        current_court: Option<String>,
        schedule: Option<Schedule>,
    },
    App {
        source: GameSource,
        current_event_id: Option<EventId>,
        current_court: Option<String>,
        schedule: Option<Schedule>,
        mode: Mode,
        collect_scorer_cap_num: bool,
        track_fouls_and_warnings: bool,
        force_keypad_numbers: bool,
        show_behind_schedule_time: bool,
        confirm_score: bool,
        hide_time: bool,
        audible_countdown: bool,
        live_updates: bool,
    },
    Display {
        white_on_right: bool,
        brightness: matrix_drawing::transmitted_data::Brightness,
        front_display_layout: crate::sim_frame::FrontDisplayLayout,
    },
    Sound {
        sound: SoundSettings,
    },
    Remotes {
        remotes: Vec<RemoteInfo>,
    },
    Language {
        original_language: Option<Language>,
        pending_language: Option<Language>,
    },
    Buzzer {
        buzzer_sound: BuzzerSound,
    },
    CustomSite {
        custom_site: CustomSite,
    },
}

impl PageEntrySnapshot {
    /// A schedule that arrives while the page is open is not an edit, so CANCEL must
    /// not take it away again.
    fn schedule_arrived(&mut self, event_id: &EventId, arrived: &Schedule) {
        if let PageEntrySnapshot::Game {
            current_event_id,
            schedule,
            ..
        }
        | PageEntrySnapshot::App {
            current_event_id,
            schedule,
            ..
        } = self
        {
            if current_event_id.as_ref() == Some(event_id) {
                *schedule = Some(arrived.clone());
            }
        }
    }

    /// Restore the snapshotted fields back onto `edited`. Touches only the
    /// fields owned by this snapshot's page; other slices are left as the user
    /// last edited them.
    pub(in crate::app) fn revert_into(self, edited: &mut EditableSettings) {
        match self {
            PageEntrySnapshot::Game {
                config,
                game_number,
                courts,
                source,
                current_event_id,
                current_court,
                schedule,
            } => {
                edited.config = config;
                edited.game_number = game_number;
                edited.courts = courts;
                edited.source = source;
                edited.current_event_id = current_event_id;
                edited.current_court = current_court;
                edited.schedule = schedule;
            }
            PageEntrySnapshot::App {
                source,
                current_event_id,
                current_court,
                schedule,
                mode,
                collect_scorer_cap_num,
                track_fouls_and_warnings,
                force_keypad_numbers,
                show_behind_schedule_time,
                confirm_score,
                hide_time,
                audible_countdown,
                live_updates,
            } => {
                edited.source = source;
                edited.current_event_id = current_event_id;
                edited.current_court = current_court;
                edited.schedule = schedule;
                edited.mode = mode;
                edited.collect_scorer_cap_num = collect_scorer_cap_num;
                edited.track_fouls_and_warnings = track_fouls_and_warnings;
                edited.force_keypad_numbers = force_keypad_numbers;
                edited.show_behind_schedule_time = show_behind_schedule_time;
                edited.confirm_score = confirm_score;
                edited.hide_time = hide_time;
                edited.audible_countdown = audible_countdown;
                edited.live_updates = live_updates;
            }
            PageEntrySnapshot::Display {
                white_on_right,
                brightness,
                front_display_layout,
            } => {
                edited.white_on_right = white_on_right;
                edited.brightness = brightness;
                edited.front_display_layout = front_display_layout;
            }
            PageEntrySnapshot::Sound { sound } => {
                edited.sound = sound;
            }
            PageEntrySnapshot::Remotes { remotes } => {
                edited.sound.remotes = remotes;
            }
            PageEntrySnapshot::Language {
                original_language,
                pending_language,
            } => {
                edited.original_language = original_language;
                edited.pending_language = pending_language;
            }
            PageEntrySnapshot::Buzzer { buzzer_sound } => {
                edited.sound.buzzer_sound = buzzer_sound;
            }
            PageEntrySnapshot::CustomSite { custom_site } => {
                edited.custom_site = custom_site;
            }
        }
    }
}

/// The page-entry snapshot of `page` taken from `edited`: the fields that page
/// owns, as `edited` holds them now. `None` for Main and User, which own none.
fn page_snapshot(page: ConfigPage, edited: &EditableSettings) -> Option<PageEntrySnapshot> {
    let snapshot = match page {
        ConfigPage::CustomSite(_) => PageEntrySnapshot::CustomSite {
            custom_site: edited.custom_site.clone(),
        },
        ConfigPage::Game => PageEntrySnapshot::Game {
            config: edited.config.clone(),
            game_number: edited.game_number.clone(),
            courts: edited.courts,
            source: edited.source,
            current_event_id: edited.current_event_id.clone(),
            current_court: edited.current_court.clone(),
            schedule: edited.schedule.clone(),
        },
        ConfigPage::App => PageEntrySnapshot::App {
            source: edited.source,
            current_event_id: edited.current_event_id.clone(),
            current_court: edited.current_court.clone(),
            schedule: edited.schedule.clone(),
            mode: edited.mode,
            collect_scorer_cap_num: edited.collect_scorer_cap_num,
            track_fouls_and_warnings: edited.track_fouls_and_warnings,
            force_keypad_numbers: edited.force_keypad_numbers,
            show_behind_schedule_time: edited.show_behind_schedule_time,
            confirm_score: edited.confirm_score,
            hide_time: edited.hide_time,
            audible_countdown: edited.audible_countdown,
            live_updates: edited.live_updates,
        },
        ConfigPage::Display => PageEntrySnapshot::Display {
            white_on_right: edited.white_on_right,
            brightness: edited.brightness,
            front_display_layout: edited.front_display_layout,
        },
        ConfigPage::Sound => PageEntrySnapshot::Sound {
            sound: edited.sound.clone(),
        },
        ConfigPage::Remotes(_, _) => PageEntrySnapshot::Remotes {
            remotes: edited.sound.remotes.clone(),
        },
        ConfigPage::Language => PageEntrySnapshot::Language {
            original_language: edited.original_language,
            pending_language: edited.pending_language,
        },
        ConfigPage::Buzzer => PageEntrySnapshot::Buzzer {
            buzzer_sound: edited.sound.buzzer_sound,
        },
        ConfigPage::Main | ConfigPage::User => return None,
    };
    Some(snapshot)
}

/// The snapshot a page is re-baselined to on coming back to it: its fields as the
/// settings in use (`live`) hold them, so an edit not yet applied stays pending.
///
/// Two fields can differ from `edited` on a remote source with nothing edited:
/// - The game lengths. Applying a game gives the engine that game's lengths and
///   leaves the editor's own alone, for a later switch to MANUAL. The page does not
///   show them on a remote source, so the editor's are kept, including a length
///   edited on MANUAL and not applied before the source was switched.
/// - The game number. The live one comes from the last tick's game snapshot, so with
///   no schedule or no court it can still name the previous site's game. No game is
///   in use then, so it is blanked: CANCEL must not put the old site's game back. It
///   is kept when the editor holds that same number, which is not an edit.
fn snapshot_in_use(
    page: ConfigPage,
    mut live: EditableSettings,
    edited: &EditableSettings,
) -> Option<PageEntrySnapshot> {
    if live.uses_remote() {
        if edited.uses_remote() {
            live.config = edited.config.clone();
        }
        let no_game_in_use = live.schedule.is_none() || live.current_court.is_none();
        if no_game_in_use && edited.game_number != live.game_number {
            live.game_number = GameNumber::new();
        }
    }
    page_snapshot(page, &live)
}

/// Whether `page`'s fields in `edited` all equal the live (applied) settings
/// `live`. The first entry to a page snapshots the edits, which may hold an edit
/// left unapplied earlier, so the page-entry snapshot cannot answer this alone.
/// DONE leaves Settings and drops the edit buffer, so it may only show when
/// this holds. False for a page that owns no fields.
///
/// The two differences `snapshot_in_use` allows for are not edits here either. So
/// DONE, like BACK, drops a length edited on MANUAL and not applied before the
/// source was switched: the page on screen does not show it.
fn page_matches_live(page: ConfigPage, edited: &EditableSettings, live: EditableSettings) -> bool {
    match snapshot_in_use(page, live, edited) {
        Some(snapshot) => !page_has_changes(page, edited, Some(&snapshot)),
        None => false,
    }
}

/// Which automatic sound the end of `period` calls for: `(end_starts_play,
/// end_stops_play)`. A break ends by starting play and a half ends by stopping it.
/// A sudden death stops play at 0:00 only when it has a maximum and so counts down
/// (`sd_counts_down`); one without a maximum counts up and has no end to announce.
fn period_end_sounds(period: GamePeriod, sd_counts_down: bool) -> (bool, bool) {
    match period {
        GamePeriod::FirstHalf
        | GamePeriod::SecondHalf
        | GamePeriod::OvertimeFirstHalf
        | GamePeriod::OvertimeSecondHalf => (false, true),
        GamePeriod::BetweenGames
        | GamePeriod::HalfTime
        | GamePeriod::PreOvertime
        | GamePeriod::OvertimeHalfTime
        | GamePeriod::PreSuddenDeath => (true, false),
        GamePeriod::SuddenDeath => (false, sd_counts_down),
    }
}

/// With CONFIRM SCORE off, whether `period` running out takes the operator to the main page.
/// Only a one-period game raises that tick in the first half, and there it never closed the open
/// page: a half-entered goal, foul or penalty, or Settings, stays up for the operator to finish.
fn period_end_shows_main_page(period: GamePeriod) -> bool {
    period != GamePeriod::FirstHalf
}

/// Whether END TIMEOUT opens the score-confirmation page. With CONFIRM SCORE off it opens only
/// where `timeout_end_would_end_game` says so, which leaves out a tie with extra time to come,
/// and one-period games.
fn end_timeout_opens_confirm_page(
    tm: &TournamentManager,
    confirm_score: bool,
    now: Instant,
) -> std::result::Result<bool, TournamentManagerError> {
    if confirm_score {
        tm.timeout_end_opens_confirm(now)
    } else {
        tm.timeout_end_would_end_game(now)
    }
}

/// START NOW normally ends a break before the 0:00 tick where `maybe_play_sound`
/// would have buzzed, so it plays what that tick would have: the start-of-play
/// buzzer, when AUTO SOUND START PLAY is on. `sd_counts_down` only affects the stop flag, never `.0`, so `false`
/// is safe here.
fn start_now_plays_buzzer(left_period: GamePeriod, auto_sound_start_play: bool) -> bool {
    period_end_sounds(left_period, false).0 && auto_sound_start_play
}

/// One countdown beep this tick when: the audible-countdown setting is on, we are
/// in a break that precedes a playing period, the whole-second value just changed,
/// and the new value is in the final 10..=1 window. Reads the RAW snapshot, so it
/// is independent of the visual "show countdown" (`hide_time`) setting.
fn should_play_countdown_beep(
    period: GamePeriod,
    new_secs: u32,
    old_secs: u32,
    audible_countdown: bool,
) -> bool {
    let is_break_before_play = matches!(
        period,
        GamePeriod::BetweenGames
            | GamePeriod::HalfTime
            | GamePeriod::PreOvertime
            | GamePeriod::OvertimeHalfTime
            | GamePeriod::PreSuddenDeath
    );
    audible_countdown
        && is_break_before_play
        && new_secs != old_secs
        && (1..=10).contains(&new_secs)
}

/// Whether the result the refbox has on file may be submitted for the game the clock just
/// left. A recorded result belongs to exactly one game and carries that game's number
/// (`LastGameInfo::game_number`).
///
/// Ending a game normally records a result for it, so the two agree and the result is sent.
/// Abandoning a game — END CURRENT GAME AND APPLY, which resets the game instead of ending
/// it — records nothing, so the newest result on file belongs to an EARLIER game. Sending
/// that under the abandoned game's number would post the previous game's score against a
/// game that was never played.
fn recorded_result_matches_ended_game(
    recorded_game: Option<&GameNumber>,
    ended_game: &GameNumber,
) -> bool {
    recorded_game == Some(ended_game)
}

/// Both teams' cap numbers for a scheduled game **on this court**, read from the
/// session cache. Empty vectors where the slot has no portal team assigned (a
/// placeholder such as "winner of A"), where no roster has arrived, or where the
/// game is not this court's -- those teams get the number pad.
///
/// The court check is defence in depth. Game numbers are unique across a whole event,
/// not per court, so a number naming a game on another court must not resolve to that
/// game's rosters here: those two teams are not in this pool at all. The number pad
/// claims nothing; a grid of the wrong team's cap numbers claims something false, so
/// the pad is the better answer.
///
/// Written when the engine still synthesised a next-game number by incrementing the
/// current one whenever a court ran out of scheduled games -- an invented number that
/// could land on another court's game, which `RecvSchedule` then adopted and the Game
/// Info page named. That is no longer so: while schedule-linked the engine reports a
/// blank rather than a guess, and every surface reads the blank as "this court has no
/// further games", so no invented number reaches here to be caught.
///
/// The check stays because it costs nothing and still answers the one case the engine
/// cannot: a game moved to a different court after the operator picked it.
///
/// A `current_court` of `None` is treated as "no court to disagree with" rather
/// than as a mismatch. That is safe because a portal setup cannot be applied
/// without a court in the first place: `EditableSettings::uwhportal_incomplete`
/// requires `current_court` to be set *and* the selected game to be on it, so
/// there is no court-less state with a game selection for a roster to resolve
/// against. Keeping it permissive also means no existing caller changes behaviour.
/// One court's games as the engine needs them, and the numbers of the games that could
/// not be given a configuration.
///
/// A game whose timing rule cannot be resolved is left OUT rather than given a default:
/// default period lengths would put the engine confidently at a position that does not
/// exist, and a wrong running clock is worse than an uncorrected one.
///
/// Those games come back as one collection rather than being reported from in here, so
/// the caller can say it once. See `refresh_court_schedule`, which is where the saying
/// happens and why it matters.
fn court_schedule_for(
    schedule: Option<&Schedule>,
    court: Option<&str>,
) -> (Vec<ScheduledGame>, Vec<GameNumber>) {
    let (Some(schedule), Some(court)) = (schedule, court) else {
        return (Vec::new(), Vec::new());
    };

    let mut games = Vec::new();
    let mut unresolved = Vec::new();

    // A skipped game (forfeited or not played) is left out of both lists, so the
    // engine's catch-up can never land on a game that will not be played.
    for game in schedule
        .games
        .values()
        .filter(|game| game.court == court)
        .filter(|game| game.skip_reason().is_none())
    {
        match schedule.get_game_timing(&game.number) {
            Some(timing) => games.push(ScheduledGame {
                number: game.number.clone(),
                start_time: game.start_time,
                config: timing.clone().into(),
                timing: Some(timing.clone()),
            }),
            None => unresolved.push(game.number.clone()),
        }
    }

    (games, unresolved)
}

/// The teams already assigned to a game, dark then light. Empty when the schedule
/// does not hold the game; a slot still waiting on a result is left out.
fn teams_in_game(schedule: &Schedule, game_num: &GameNumber) -> Vec<TeamId> {
    schedule
        .games
        .get(game_num)
        .map(|game| {
            [&game.dark, &game.light]
                .into_iter()
                .filter_map(|team| team.assigned().cloned())
                .collect()
        })
        .unwrap_or_default()
}

/// The teams whose cap numbers to ask for when a schedule arrives: every team with
/// no list held yet, plus the next game's teams even when theirs is held, because a
/// number may have been corrected on the site since. Each team at most once.
fn rosters_to_fetch(
    schedule: &Schedule,
    held: &BTreeMap<TeamId, Vec<u8>>,
    next_game: Option<&GameNumber>,
) -> Vec<TeamId> {
    let next_teams = next_game
        .map(|game_num| teams_in_game(schedule, game_num))
        .unwrap_or_default();

    let mut seen = BTreeSet::new();
    let mut to_fetch = Vec::new();
    for game_num in schedule.games.keys() {
        for id in teams_in_game(schedule, game_num) {
            let wanted = !held.contains_key(&id) || next_teams.contains(&id);
            if wanted && seen.insert(id.clone()) {
                to_fetch.push(id);
            }
        }
    }
    to_fetch
}

fn rosters_for_scheduled_game(
    schedule: Option<&Schedule>,
    team_rosters: &BTreeMap<TeamId, Vec<u8>>,
    current_court: Option<&str>,
    game_num: &GameNumber,
) -> BlackWhiteBundle<Vec<u8>> {
    let mut out = BlackWhiteBundle {
        black: Vec::new(),
        white: Vec::new(),
    };

    if let Some(schedule) = schedule {
        if let Some(game) = schedule.games.get(game_num) {
            if current_court.is_none_or(|court| game.court == court) {
                for (color, team) in [(Color::Black, &game.dark), (Color::White, &game.light)] {
                    if let Some(numbers) = team.assigned().and_then(|id| team_rosters.get(id)) {
                        out[color] = numbers.clone();
                    }
                }
            }
        }
    }

    out
}

/// The game whose roster the player picker must offer, or `None` to use the copy
/// pinned at kickoff.
///
/// The picker must always offer the roster of the game an entry made *now* would
/// land on. Between games -- including before the first kickoff of a session,
/// which is where the app sits from launch until the first game begins -- that is
/// the game about to start, so the picker follows `next_game_number`. It is read
/// live rather than pinned, so a roster arriving mid-break appears instead of
/// being locked out until the next kickoff.
///
/// During play it is the running game, and the copy pinned at kickoff is used
/// instead of a fresh lookup. That is what stops an answer from the site that arrives
/// mid-game (the kickoff itself asks for the next game's teams) moving numbers under the
/// operator's hand, and with it keeps the grid design's guarantee that a number recorded
/// during a game is present on that game's grid.
///
/// Deliberately **not** `GameSnapshot::game_number()`, which looks like the right
/// answer and is not. That helper returns `next_game_number` only when
/// `BetweenGames && !is_old_game`; the post-game window is the *other* half,
/// `BetweenGames && is_old_game` (`is_old_game` is `!has_reset`, and `reset()`
/// has not yet run). So for the first two minutes of every break the helper names
/// the **finished** game, and using it here would put the previous game's players
/// on offer -- the exact bug this change exists to fix.
///
/// Note the two halves are easy to invert. `is_old_game` is *also* true throughout
/// normal play, so it is never a standalone test for "the game has ended".
fn picker_roster_game(snapshot: &GameSnapshot) -> Option<&GameNumber> {
    if snapshot.current_period == GamePeriod::BetweenGames {
        Some(&snapshot.next_game_number)
    } else {
        None
    }
}

/// The anchor after a game leaves the clock: advanced only when the result that
/// was recorded belongs to the game that just ended.
///
/// `recorded` is the game number the newest recorded result belongs to, or `None`
/// when no result was recorded at all. Both non-matching cases mean the game was
/// abandoned or interrupted, and the anchor must not move — the same game is
/// offered again, which is recoverable, where skipping it is not.
fn anchor_after_game_end(
    recorded: Option<&GameNumber>,
    ended: &GameNumber,
    scheduled_start: Option<time::OffsetDateTime>,
    current: (Option<GameNumber>, Option<time::OffsetDateTime>),
) -> (Option<GameNumber>, Option<time::OffsetDateTime>) {
    if recorded_result_matches_ended_game(recorded, ended) {
        (Some(ended.clone()), scheduled_start)
    } else {
        current
    }
}

/// What the restart note should record about the game.
///
/// The distinction that matters is **knowledge versus ignorance**. Treating the
/// two alike is what made this note dangerous twice over: writing a guess into
/// it brought a finished court back as game 1, which replayed and re-posted the
/// day; writing a blank instead erased a mid-event operator's resume point,
/// sending the next launch back to the earliest game on the court.
#[derive(Debug, PartialEq, Eq)]
enum LinkNoteGame {
    /// Knowledge. `Some(number)` is the game the operator is on; `None` means
    /// this court's schedule is finished — remember the court, but no game, so
    /// a restart comes back to the same state.
    Write(Option<GameNumber>),
    /// Ignorance: the engine has only an arithmetic guess, so there is nothing
    /// worth recording. Leave any existing note exactly as it is.
    ///
    /// Unreachable from the one live caller: `persist_link_session` writes only
    /// while `uses_remote()`, and `commit_source` keeps the engine's linkage in
    /// step with that, and a linked engine never answers with arithmetic. Kept
    /// deliberately — the drift it guards against would write a guess into the
    /// note, which has twice replayed and re-posted a finished court's day.
    Unknown,
}

/// Decide what the restart note should say, from the **live engine** — never
/// from the cached `self.snapshot`. The finished state deliberately holds the
/// break clock stopped, and a stopped clock is what stops snapshots being
/// regenerated, so the cached copy goes stale exactly when this matters.
fn link_note_game(tm: &TournamentManager) -> LinkNoteGame {
    if tm.current_period() != GamePeriod::BetweenGames {
        // A game is in progress: that game is the operator's place.
        return LinkNoteGame::Write(Some(tm.game_number()));
    }

    if let Some(info) = tm.next_game_info() {
        // A schedule supplied this game — the only source we trust.
        return LinkNoteGame::Write(Some(info.number.clone()));
    }

    // With no next-game info, a blank number is the engine reporting that it was
    // *told* this court is finished. Anything else is the arithmetic fallback
    // `game_number + 1` — ignorance wearing the shape of an answer.
    if tm.next_game_number().is_empty() {
        LinkNoteGame::Write(None)
    } else {
        LinkNoteGame::Unknown
    }
}

/// What a new snapshot means for the app, given how the engine reached it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SnapshotTransition {
    /// A sleep catch-up re-placed the engine onto a different game. The app owes it
    /// the same next-game and roster refresh an ordinary kickoff gets -- but NOT a
    /// result submission, because nobody played the game that was left behind.
    CaughtUpToNewGame,
    /// A game ended in the ordinary way; its result is owed to the portal.
    GameEnded,
    /// A game began in the ordinary way.
    GameStarted,
    /// A tick that describes a game the engine has already left. The app last stored
    /// a between-games snapshot and this one says a game is in play, yet the engine
    /// itself is between games right now. The usual way to get here is a mid-game
    /// RESTART: a tick generated just before it was still queued in the updater
    /// channel when the restart put the engine back between games. Applying it would
    /// read as a kickoff -- running the kickoff refresh and flashing the abandoned
    /// game back onto the panel. Dropping it is safe because the updater keeps
    /// ticking: the next tick is generated from the engine as it is now and carries
    /// the true state.
    Stale,
    Nothing,
}

/// Decide what a snapshot means, from the snapshot pair and the marker that arrived
/// WITH the new one.
///
/// `caught_up` is deliberately a parameter rather than something read off the engine.
/// The engine flag describes the engine *now*; this function is asked about a snapshot
/// that may have been generated some time ago and queued. Reading the flag here would
/// let a stale snapshot consume a marker meant for a later one -- see
/// `a_stale_snapshot_is_not_mistaken_for_a_catch_up`.
///
/// And when the marker IS present, `prev` is not consulted at all. The engine already
/// knows whether the catch-up changed game; `prev` only records what the app last
/// stored, which a synchronous `apply_snapshot` -- `RecvSchedule` is one -- can have
/// advanced to the placed game while the marked tick was still queued. Diffing against
/// it would read a catch-up that crossed two games as "nothing changed" and skip the
/// kickoff refresh, leaving the previous game's cap numbers on the grid and parking the
/// court at 0:00 when the placed game ends.
///
/// `engine_period` is the period the engine is in at the moment the snapshot is applied
/// -- read live, not off any snapshot. It decides only one case: a between-games ->
/// in-play pair while the engine is between games is `Stale`, not a kickoff. A real
/// kickoff always has the engine in play by the time its tick is applied. The marker
/// arms come first and deliberately bypass the stale rule, because the marker is taken
/// under the same lock as its snapshot. A catch-up tick queued behind a mid-game
/// restart would still be applied; that needs a sleep at the instant of the tap, and
/// it is accepted.
fn snapshot_transition(
    prev: &GameSnapshot,
    next: &GameSnapshot,
    caught_up: Option<CatchUp>,
    engine_period: GamePeriod,
) -> SnapshotTransition {
    match caught_up {
        Some(CatchUp::NewGame) => return SnapshotTransition::CaughtUpToNewGame,
        // A catch-up within the same game moves the period without a game having ended
        // or begun in the ordinary sense. Reading its transition as a game ending would
        // submit a result for a game that was slept through.
        Some(CatchUp::SameGame) => return SnapshotTransition::Nothing,
        None => {}
    }

    if next.current_period != prev.current_period {
        if next.current_period == GamePeriod::BetweenGames {
            return SnapshotTransition::GameEnded;
        }
        if prev.current_period == GamePeriod::BetweenGames {
            if engine_period == GamePeriod::BetweenGames {
                return SnapshotTransition::Stale;
            }
            return SnapshotTransition::GameStarted;
        }
    }

    SnapshotTransition::Nothing
}

impl RefBoxApp {
    /// Apply a snapshot the app generated itself, synchronously, from the live engine.
    /// Such a snapshot is by definition current, so it can never be the stale half of
    /// a catch-up race -- and it is never the message the catch-up marker travels on.
    fn apply_snapshot(&mut self, new_snapshot: GameSnapshot) -> Task<Message> {
        self.apply_tick(new_snapshot, None)
    }

    /// The projected lateness the DELAY indicator works from: `None` when the operator
    /// has turned the indicator off, otherwise the engine's figure for right now. The
    /// view and `refresh_delay_state` both read it, so they always agree.
    fn current_behind_schedule(&self) -> Option<Duration> {
        if self.config.show_behind_schedule_time {
            self.tm.lock().behind_schedule(Instant::now())
        } else {
            None
        }
    }

    /// Update the DELAY indicator's show/hide memory from the current figure. Takes the
    /// `tm` lock briefly, so no caller may hold a `tm` guard across it.
    fn refresh_delay_state(&mut self) {
        self.delay_showing = delay_visible(self.delay_showing, self.current_behind_schedule());
    }

    /// Apply a snapshot together with the marker that arrived with it.
    ///
    /// Takes the `tm` lock once, briefly, to read the engine's current period, so no
    /// caller may hold a `tm` guard across this call: the lock does not re-enter, and a
    /// caller still holding it would deadlock the app.
    fn apply_tick(
        &mut self,
        new_snapshot: GameSnapshot,
        caught_up: Option<CatchUp>,
    ) -> Task<Message> {
        // Both read under one lock. `sd_counts_down` comes from the engine's live
        // config, never `self.config.game`, which lags a Portal game's timing (adopted
        // by the engine at kick-off) until settings are applied.
        let (engine_period, sd_counts_down) = {
            let tm = self.tm.lock();
            (tm.current_period(), tm.sd_counts_down())
        };
        let mut task = Task::none();
        match snapshot_transition(&self.snapshot, &new_snapshot, caught_up, engine_period) {
            SnapshotTransition::CaughtUpToNewGame | SnapshotTransition::GameStarted => {
                // A different game is running now, so the next-game info and the
                // rosters both need the same refresh an ordinary kickoff gives them.
                // Without this the court parks at 0:00 when the placed game ends, and
                // the player grid keeps the previous game's cap numbers.
                task = self.handle_game_start(&new_snapshot.game_number);
            }
            SnapshotTransition::GameEnded => {
                task = self.handle_game_end(&new_snapshot.game_number);
            }
            SnapshotTransition::Stale => {
                // Neither stored nor sent: the next tick carries the true state.
                // Returns before `publish_snapshot` on purpose -- a dropped tick must
                // not become the snapshot the next one is compared against.
                warn!(
                    "Dropping a stale tick for game {} (engine is between games; app last \
                     stored game {})",
                    new_snapshot.game_number, self.snapshot.game_number
                );
                return Task::none();
            }
            SnapshotTransition::Nothing => {}
        }

        self.publish_snapshot(new_snapshot, sd_counts_down);
        task
    }

    /// Stamp a snapshot with this refbox's event and site, play any sound it calls
    /// for, send it to the displays and store it as the app's current snapshot.
    ///
    /// This is the tail of `apply_tick`, split out for a caller that must publish a
    /// snapshot WITHOUT running the transition rules: a mid-game restart moves the
    /// engine from in play to between games, which `snapshot_transition` would read
    /// as `GameEnded` and answer by filing a result for the abandoned game. Storing
    /// into `self.snapshot` is what the stale rule compares the next tick against,
    /// so publishing here is also what makes a queued in-play tick read as stale.
    ///
    /// Takes no `tm` lock, but callers have no reason to hold one across it either.
    fn publish_snapshot(&mut self, mut new_snapshot: GameSnapshot, sd_counts_down: bool) {
        new_snapshot.event_id = self.current_event_id.clone();
        // The address this refbox's own portal client is pointed at, so a consumer resolving names
        // from a portal looks them up where refbox looks them up. `current_site` is the value the
        // client is built from -- already accounting for the override env var, Rugby mode's
        // separate portal, and a custom site -- so this reports rather than re-derives, instead of
        // computing a second answer that could drift from the client's.
        //
        // It does NOT follow that the reported address always has a live client behind it.
        // `repoint_client` returns early without assigning `current_site` when there is no client
        // (degraded start) or when one cannot be built, so after such an APPLY this keeps naming
        // the startup site. The field's own doc is deliberate about that: it says where lookups
        // do or would go, not that any are happening.
        //
        // Credentials are stripped first: this feed is unauthenticated and bound to every
        // interface, and a custom site is stored exactly as the operator typed it, so a URL
        // entered as `https://user:password@host/...` would otherwise broadcast the password to
        // everyone on the pool LAN. An address that will not parse reports `None` rather than a
        // guess -- see `strip_credentials`.
        new_snapshot.portal_base_url = published_site_address(&self.current_site);

        self.maybe_play_sound(&new_snapshot, sd_counts_down);
        if let Err(e) = self.update_sender.send_snapshot(
            new_snapshot.clone(),
            self.config.hardware.white_on_right,
            self.config.hardware.brightness,
        ) {
            // Channel-full or closed: the next snapshot re-sends fresh state,
            // so dropping one is acceptable -- never crash the refbox over a
            // slow/stalled display consumer.
            warn!("Failed to send snapshot to displays: {e:?}");
        }
        self.snapshot = new_snapshot;
    }

    /// Close TIME EDIT (APPLY or CANCEL) when a schedule reply was held while it was open.
    ///
    /// The order matters. The clock is first put back as it was when the page opened,
    /// without the operator's values; the page is closed; the held reply is then acted
    /// on exactly as if it had just arrived (it may revive a court and start its
    /// break); and only then are the values the operator actually changed set, with
    /// the clock stopped around them. Setting them before the reply was the old order,
    /// and a revive that started the break made that set fail on a running clock. An
    /// APPLY that changed nothing therefore behaves like CANCEL (PO ruling).
    ///
    /// No engine error on this path is unwrapped: each is logged and the rest carries on.
    fn finish_time_edit_with_held_schedule(
        &mut self,
        canceled: bool,
        was_running: bool,
        edited: (Duration, Option<Duration>),
        held: (EventId, Schedule, u64),
    ) -> Task<Message> {
        let mut tasks = Vec::new();

        // 1. Resume the clock as it was, the operator's values not applied yet.
        let mut tm = self.tm.lock();
        let now = Instant::now();
        if was_running {
            tm.start_clock(now);
            if let Err(e) = tm.update(now) {
                error!("Could not update the clock on closing TIME EDIT: {e}");
            }
        }
        let snapshot = tm.generate_snapshot(now);
        drop(tm);
        match snapshot {
            Some(snapshot) => tasks.push(self.apply_snapshot(snapshot)),
            None => error!("Could not generate a snapshot on closing TIME EDIT"),
        }

        // 2. Close the page before the replay, or the replay would be held again.
        self.app_state = self.last_app_state.clone();
        trace!("AppState changed to {:?}", self.app_state);

        // 3. Act on the held reply, running every check `RecvSchedule` makes.
        let (event_id, schedule, issued_at) = held;
        info!(
            "TIME EDIT closed; acting on the schedule for event {} held while it was open",
            event_id.full()
        );
        // The replay must not hide the message that closed the page from the
        // repeated-message guard, or a double-tapped APPLY / CANCEL would run twice.
        let closing_message = self.last_message.clone();
        tasks.push(self.update(Message::RecvSchedule(event_id, schedule, issued_at)));
        self.last_message = closing_message;

        // 4. Set only what the operator changed, over whatever the reply did.
        let (game, timeout) = time_edit_changes(canceled, self.time_edit_old, edited);
        if game.is_some() || timeout.is_some() {
            let mut tm = self.tm.lock();
            // A fresh instant: the replay read the clock after step 1's `now`.
            let now = Instant::now();
            let running = tm.clock_is_running();
            if let Err(e) = tm.stop_clock(now) {
                error!("Could not stop the clock to apply TIME EDIT: {e}");
            }
            if let Some(time) = game {
                if let Err(e) = tm.set_game_clock_time(time) {
                    error!("Could not set the game clock from TIME EDIT: {e}");
                }
            }
            if let Some(time) = timeout {
                if let Err(e) = tm.set_timeout_clock_time(time) {
                    warn!("Could not set the timeout clock from TIME EDIT: {e}");
                }
            }
            if running {
                tm.start_clock(now);
                if let Err(e) = tm.update(now) {
                    error!("Could not update the clock after applying TIME EDIT: {e}");
                }
            }
            let snapshot = tm.generate_snapshot(now);
            drop(tm);
            match snapshot {
                Some(snapshot) => tasks.push(self.apply_snapshot(snapshot)),
                None => error!("Could not generate a snapshot after applying TIME EDIT"),
            }
        }

        Task::batch(tasks)
    }

    /// Restart the game in play, after the operator confirmed RESTART GAME.
    ///
    /// The score, fouls and penalties are discarded and the court goes back to the
    /// break before this same game, counting down to its scheduled start under the
    /// current timing rules. Nothing is filed for the abandoned game: the snapshot is
    /// published with `publish_snapshot`, not `apply_snapshot`, because the transition
    /// rules would read in play -> between games as a game ending and run
    /// `handle_game_end`.
    fn restart_current_game(&mut self) -> Task<Message> {
        // The clock kept running while the confirmation page was up, and a game
        // ends by itself when its last period runs out -- so the check made when
        // RESTART was tapped may now be stale. Re-take it here. A game that ended
        // in the meantime has already had its result filed and its break started;
        // restarting it now would wipe that result off the panel and run a second
        // break for a game that is over. The source can also have been switched to
        // manual since, and RESTART is only offered for a remote schedule (the
        // restart re-reads this game's slot from it).
        if !self.uses_remote() {
            warn!("RESTART GAME confirmed, but the refbox is no longer on a remote schedule");
            self.app_state = AppState::MainPage;
            trace!("AppState changed to {:?}", self.app_state);
            return Task::none();
        }

        // Read the game number on its own, guard dropped at the end of the
        // statement: the schedule lookup below borrows `self`, not `tm`.
        let (period, number) = {
            let tm = self.tm.lock();
            (tm.current_period(), tm.game_number())
        };
        if period == GamePeriod::BetweenGames {
            warn!("RESTART GAME confirmed, but game {number} has already ended; nothing changed");
            self.app_state = AppState::MainPage;
            trace!("AppState changed to {:?}", self.app_state);
            return Task::none();
        }

        // This game's own slot. A game missing from the schedule gives no timing and
        // no start; the countdown then runs to this game's own slot. Mid-game that slot
        // is already past, so the break comes out at `minimum_break`.
        let (game, timing) = self
            .schedule
            .as_ref()
            .map(|schedule| schedule.get_game_and_timing(&number))
            .unwrap_or((None, None));
        let info = NextGameInfo {
            number: number.clone(),
            timing: timing.cloned(),
            start_time: game.map(|g| g.start_time),
        };

        let now = Instant::now();
        let mut tm = self.tm.lock();
        if let Err(e) = tm.restart_game(info, now) {
            // `NotInGame` here means the game ended between the check above and this
            // lock, and nothing changed. Any other engine error comes from a later step
            // and may leave a partial reset; that case is not expected in practice.
            drop(tm);
            warn!("RESTART GAME for game {number} refused: {e}");
            self.app_state = AppState::MainPage;
            trace!("AppState changed to {:?}", self.app_state);
            return Task::none();
        }
        self.config.game = tm.config().clone();
        let snapshot = match tm.generate_snapshot(now) {
            Some(snapshot) => snapshot,
            None => {
                // The engine has restarted; only this one frame is missing. The
                // updater's next tick carries the between-games state to the panel.
                drop(tm);
                warn!("Game {number} restarted, but its snapshot could not be generated");
                self.app_state = AppState::MainPage;
                trace!("AppState changed to {:?}", self.app_state);
                return Task::none();
            }
        };
        // Read from the engine while the lock is still held, never from
        // `self.config.game` (see `apply_tick`).
        let sd_counts_down = tm.sd_counts_down();
        // Released before any app code runs. Neither call below takes the lock
        // today, but it does not re-enter, so a guard held across app code is a
        // deadlock waiting for the first caller that does.
        drop(tm);

        self.publish_snapshot(snapshot, sd_counts_down);
        self.app_state = AppState::MainPage;
        trace!("AppState changed to {:?}", self.app_state);

        // Re-read the schedule so a timing change published since kickoff is picked up.
        // A new timing rule from the fresh schedule is stored and applied when the
        // restarted game kicks off; the break itself is re-timed only if the game's
        // start time moved. A failed fetch changes nothing: the restart on the rules
        // already loaded stands.
        match (
            self.current_event_id.clone(),
            self.uwhportal_client.is_some(),
        ) {
            (Some(event_id), true) => self.request_schedule(event_id),
            _ => Task::none(),
        }
    }

    fn maybe_play_sound(&self, new_snapshot: &GameSnapshot, sd_counts_down: bool) {
        // A break that will start nothing must not be announced: no 30-second whistle,
        // no start-of-play buzzer at 0:00 and no countdown beeps on the way there.
        // Once the court's last game has ended the clock stops dead, so the common path
        // never reaches 30 seconds; this matters for the other ordering, where a break
        // is already counting down when a schedule refresh reports the court finished.
        // All three sounds are gated on it: the 30-second whistle, the start-of-play
        // buzzer at 0:00, and the countdown beeps on the way there.
        let starts_nothing = new_snapshot.court_schedule_finished();

        let (play_whistle, play_buzzer) = match new_snapshot.timeout {
            Some(TimeoutSnapshot::Black(time)) | Some(TimeoutSnapshot::White(time)) => {
                match self.snapshot.timeout {
                    Some(TimeoutSnapshot::Black(old_time))
                    | Some(TimeoutSnapshot::White(old_time)) => (
                        time != old_time && time == 15,
                        time != old_time && time == 0,
                    ),
                    _ => (false, false),
                }
            }
            Some(TimeoutSnapshot::Ref(_)) | Some(TimeoutSnapshot::PenaltyShot(_)) => (false, false),
            None => {
                // A sudden death without a maximum needs no exclusion here: it is
                // neither a whistle period nor, per `period_end_sounds`, a buzz period.
                let prereqs = new_snapshot.secs_in_period != self.snapshot.secs_in_period;

                let is_whistle_period = match new_snapshot.current_period {
                    GamePeriod::BetweenGames
                    | GamePeriod::HalfTime
                    | GamePeriod::PreOvertime
                    | GamePeriod::OvertimeHalfTime
                    | GamePeriod::PreSuddenDeath => true,
                    GamePeriod::FirstHalf
                    | GamePeriod::SecondHalf
                    | GamePeriod::OvertimeFirstHalf
                    | GamePeriod::OvertimeSecondHalf
                    | GamePeriod::SuddenDeath => false,
                };

                let (end_starts_play, end_stops_play) =
                    period_end_sounds(new_snapshot.current_period, sd_counts_down);

                let is_buzz_period = end_starts_play && self.config.sound.auto_sound_start_play
                    || end_stops_play && self.config.sound.auto_sound_stop_play;

                (
                    prereqs
                        && is_whistle_period
                        && !starts_nothing
                        && new_snapshot.secs_in_period == 30,
                    prereqs
                        && is_buzz_period
                        && !starts_nothing
                        && new_snapshot.secs_in_period == 0,
                )
            }
        };

        let play_countdown = new_snapshot.timeout.is_none()
            && !starts_nothing
            && should_play_countdown_beep(
                new_snapshot.current_period,
                new_snapshot.secs_in_period,
                self.snapshot.secs_in_period,
                self.config.audible_countdown,
            );

        if play_whistle {
            info!("Triggering whistle");
            self.sound.trigger_whistle();
        } else if play_buzzer {
            info!("Triggering buzzer");
            self.sound.trigger_buzzer();
        }

        if play_countdown {
            info!("Triggering countdown beep");
            self.sound.trigger_countdown_beep();
        }
    }

    /// Beep-test variant of `maybe_play_sound`. Compares a freshly-generated
    /// `BeepTestSnapshot` against `self.beep_test_snapshot` and fires the
    /// whistle (5 s before lap end) or the buzzer (at lap end, gated by
    /// the operator's auto-start/stop sound settings). Ported verbatim
    /// from `beep-test/src/app/mod.rs::maybe_play_sound`.
    fn maybe_play_beep_test_sound(&self, new_snapshot: &BeepTestSnapshot) {
        use crate::beep_test::snapshot::BeepTestPeriod;

        let (play_whistle, play_buzzer) = {
            let prereqs = new_snapshot.secs_in_period != self.beep_test_snapshot.secs_in_period;

            // Pre is gone — the only period variant is Level(_), which always
            // warrants whistle/buzzer triggers. Keeping the explicit match makes
            // the intent clear and stays correct if a new variant is added later.
            let is_whistle_period = matches!(new_snapshot.current_period, BeepTestPeriod::Level(_));

            let (end_starts_play, end_stops_play) = (true, false);

            let is_buzz_period = end_starts_play && self.config.sound.auto_sound_start_play
                || end_stops_play && self.config.sound.auto_sound_stop_play;

            (
                prereqs && is_whistle_period && new_snapshot.secs_in_period == 5,
                prereqs && is_buzz_period && new_snapshot.secs_in_period == 0,
            )
        };

        if play_whistle {
            info!("Triggering whistle");
            self.sound.trigger_whistle();
        } else if play_buzzer {
            info!("Triggering buzzer");
            self.sound.trigger_buzzer();
        }
    }

    /// Return the BeepTest page and engine to the idle (pre-START) state:
    /// green START, greyed RESET, LEVEL and LAP at 0, table cleared. Shared
    /// by the operator's RESET button and the automatic reset that fires
    /// when the schedule completes.
    fn reset_beep_test_state(&mut self, now: Instant) {
        if let Some(ref mut bt_tm) = self.beep_test_tm {
            bt_tm.reset_beep_test_now(now);
        }
        self.beep_test_snapshot = BeepTestSnapshot::default();
        self.beep_test_has_run = false;
    }

    /// Fetch the UWH Portal's event list — always from the portal itself.
    ///
    /// Deliberately not through `uwhportal_client`: that client follows the
    /// *committed* source, so on a custom site it points at the operator's own
    /// server, which has no portal event list and no reason to be asked for
    /// one. A client built here for the portal keeps the list loading whatever
    /// the refbox is committed to, and — unlike repointing — does not move
    /// where results are sent, which must keep going to the site they were
    /// queued for until an APPLY says otherwise.
    ///
    /// Carries no credential at all. `build_site_client` files no key -- keys belong to a
    /// (site, event) pair and no event is named here -- and the event list is not a privileged
    /// endpoint, so none is needed. This paragraph previously described where its token came
    /// from and how `UWH_PORTAL_SCRAMBLE_TOKEN` interacted with it; neither has been true since
    /// the key store landed.
    ///
    /// Deliberately NOT stamped with `site_generation`, unlike every other
    /// reply in this group. This fetch does not use the live client at all — it
    /// builds its own against the portal, so its answer is portal data whatever
    /// source the refbox is committed to, and `set_portal_list` files it in the
    /// portal bucket either way. Stamping it would drop a perfectly good event
    /// list whenever a source switch happened while it was in flight, emptying
    /// the event picker in a way that looks like a network fault — and would
    /// undo `297ff166`, which made the list load regardless of source on
    /// purpose. The guard belongs on replies whose meaning depends on which
    /// site answered; this one's does not.
    fn request_event_list(&mut self) -> Task<Message> {
        self.event_list_retry.issued();
        self.events.portal_asked();
        let target = portal_target(self.config.mode, self.require_https);
        let Some(client) = build_site_client(&target) else {
            // build_site_client has already logged why.
            return Task::none();
        };
        // The future captures nothing (`impl Future + use<>`), so the client can
        // be dropped here rather than held across the await.
        let request = client.get_event_list(self.list_all_events, true);
        Task::future(async move {
            match request.await {
                Ok(events) => {
                    info!("Got event list");
                    Message::RecvEventList(events)
                }
                Err(e) => {
                    // Expected whenever there is no route to the portal — a
                    // custom site on a closed poolside network, or manual games
                    // offline. Only the EVENT row shows it; while the portal is the
                    // source the list is asked for again (see `PortalUiTick`).
                    error!("Failed to get event list: {e}");
                    Message::EventListFailed {
                        unreachable: token_status_after_error(e) == TokenStatus::NoConnection,
                    }
                }
            }
        })
    }

    /// The site in use has just answered, so what it could not be asked for is asked for on
    /// the next tick. Without this each piece waits out its own 15 seconds, and one row says
    /// "Connected" over another still saying "No Connection".
    fn site_answered(&mut self) {
        let now = Instant::now();
        self.event_list_retry.hurry(now);
        self.event_fetch_retries.hurry(now);
        self.token_recheck.hurry(now);
    }

    /// The operator opened Game Options or tapped EVENT: ask for a missing event list now
    /// rather than at the next automatic retry. The row reads "Loading..." until the attempt
    /// ends, also when an automatic retry was already in flight.
    fn look_for_event_list(&mut self) -> Task<Message> {
        let awaiting_list = self.events.awaiting_list(self.active_source());
        if event_list_look_due(self.event_list_retry, awaiting_list) {
            return self.request_event_list();
        }
        if awaiting_list {
            self.events.portal_asked();
        }
        Task::none()
    }

    /// Directory the running binary lives in (where the new binary is swapped
    /// in and where the `refbox-v*.bak` backup is kept). `None` if the install
    /// path couldn't be resolved at startup.
    fn updater_install_dir(&self) -> Option<std::path::PathBuf> {
        self.install_path
            .as_ref()
            .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
    }

    /// Scratch path the downloaded binary is written to before verification and
    /// the swap. Lives next to the running binary so the final swap is a rename
    /// within one filesystem.
    fn updater_temp_path(&self) -> Option<std::path::PathBuf> {
        self.updater_install_dir()
            .map(|d| d.join(crate::updater::swap::DOWNLOAD_FILE))
    }

    /// The newest `refbox-v*.bak` backup next to the binary, if any.
    fn find_update_backup(&self) -> Option<std::path::PathBuf> {
        let running = crate::updater::version::Version::parse(env!("CARGO_PKG_VERSION"))?;
        crate::updater::swap::newest_backup(&self.updater_install_dir()?, running)
    }

    fn request_teams_list(&mut self, event_id: EventId) -> Task<Message> {
        self.event_fetch_retries
            .issued(&event_id, EventFetch::Teams);
        if let Some(client) = &self.uwhportal_client {
            // The site this request goes out against, carried on the reply.
            let issued_at = self.site_generation;
            // why this cannot panic: the guard is held only long enough to build
            // the request and is dropped before the await, and no writer panics
            // while holding it. `request_event_list` used to carry this note and
            // the sites below pointed at it, but it builds its own client now and
            // takes no lock at all — so the justification lives here instead.
            let request = client.lock().unwrap().get_event_teams(&event_id);
            Task::future(async move {
                match request.await {
                    Ok(teams) => {
                        info!("Got teams list");
                        Message::RecvTeamsList(event_id, teams, issued_at)
                    }
                    Err(e) => {
                        error!("Failed to get teams list: {e}");
                        Message::EventFetchFailed {
                            event: event_id,
                            fetch: EventFetch::Teams,
                            unreachable: site_did_not_answer(e.as_ref()),
                            issued_at,
                        }
                    }
                }
            })
        } else {
            Task::none()
        }
    }

    fn request_team_roster(&self, team_id: TeamId) -> Task<Message> {
        if let Some(client) = &self.uwhportal_client {
            // The site this request goes out against, carried on the reply so
            // the handler can tell a roster from the site the refbox is on now
            // from one still arriving from the site it has left. Read here, at
            // the moment the request is issued, because that is the only point
            // at which the answer is known. This was a `GameSource` until the
            // reply-origin work: a source tag cannot distinguish one custom
            // site from another, and rosters are exactly where that bites,
            // because the cache is keyed by team id alone.
            let issued_at = self.site_generation;
            // why this cannot panic: see `request_teams_list` above.
            let request = client.lock().unwrap().get_team_roster(&team_id);
            Task::future(async move {
                match request.await {
                    Ok(players) => {
                        let numbers = usable_cap_numbers(&players);
                        info!(
                            "Got roster for team {}: {} numbered players",
                            team_id.full(),
                            numbers.len()
                        );
                        Message::RecvTeamRoster(team_id, numbers, issued_at)
                    }
                    Err(e) => {
                        // A failure must leave whatever is cached untouched, so
                        // this reports nothing rather than an empty roster.
                        error!("Failed to get roster for team {}: {e}", team_id.full());
                        Message::NoAction
                    }
                }
            })
        } else {
            Task::none()
        }
    }

    fn request_schedule(&mut self, event_id: EventId) -> Task<Message> {
        self.event_fetch_retries
            .issued(&event_id, EventFetch::Schedule);
        // The privileged schedule endpoint is the only per-event authenticated fetch, and it is
        // where a wrong key shows up as a court list that never loads. It carries the key filed
        // for the event it asks about, on a client of its own, so asking about an event other than
        // the linked one cannot disturb what the background tasks are holding.
        if let Some(client) = client_for_event(&self.current_site, &self.config, &event_id) {
            // The site this request goes out against, carried on the reply.
            // Read at the moment of issue — the only point at which it is known.
            let issued_at = self.site_generation;
            let schedule_req = client.get_event_schedule_privileged(&event_id);
            let names_req = client.get_event_referee_name_map_from_referees(&event_id);
            Task::future(async move {
                let mut schedule = match schedule_req.await {
                    Ok(s) => s,
                    Err(e) => {
                        error!("Failed to get schedule: {e}");
                        return Message::EventFetchFailed {
                            event: event_id,
                            fetch: EventFetch::Schedule,
                            unreachable: site_did_not_answer(e.as_ref()),
                            issued_at,
                        };
                    }
                };
                // Fetch referee display names from the public /referees endpoint.
                // If the call fails (e.g. no network), log at warn level and proceed
                // without names — the schedule still loads and refs show "-".
                let name_map = match names_req.await {
                    Ok(map) => map,
                    Err(e) => {
                        warn!("Failed to fetch referee names: {e}");
                        Default::default()
                    }
                };
                for game in schedule.games.values_mut() {
                    if let Some(assignments) = &mut game.referee_assignments {
                        for assignment in assignments.iter_mut() {
                            if let Some(uid) = &assignment.user_id {
                                if let Some(name) = name_map.get(uid) {
                                    assignment.display_name = Some(name.clone());
                                }
                            }
                        }
                    }
                }
                info!("Got schedule");
                Message::RecvSchedule(event_id, schedule, issued_at)
            })
        } else {
            // Not `Task::none()`. `RequestPortalRefresh` arms the spinner on a condition this
            // function no longer depends on -- it builds its own client now -- and disarms it by
            // translating `NoAction`. Falling silent here leaves REFRESH spinning forever.
            Task::done(Message::NoAction)
        }
    }

    fn request_uwhportal_token(&self, event_id: &EventId, code: u32) -> Task<Message> {
        if let Some(client) = &self.uwhportal_client {
            // The site this login goes out against, carried on the reply. Read
            // here, at the moment of issue, because that is the only point at
            // which the answer is known. It matters more here than anywhere
            // else in this group: what comes back is an access key, so a reply
            // resolved against the wrong site hands one site's credential to
            // another rather than merely showing stale data.
            let issued_at = self.site_generation;
            // The event this login was issued for, captured here rather than
            // read back off `self` when the reply lands -- see the field
            // comment on `Message::RecvPortalToken`.
            let event = event_id.clone();
            // why this cannot panic: see `request_teams_list` above.
            let request = client.lock().unwrap().login_to_portal(event_id, code);
            let site = login_site_name(self.current_site.kind, self.config.mode);
            Task::future(async move {
                match request.await {
                    Ok(token) => {
                        info!("Got a response from a login request to {site}");
                        Message::RecvPortalToken(token, event, issued_at)
                    }
                    Err(e) => {
                        error!("Failed to get an access key from {site}: {e}");
                        Message::PortalLoginFailed(event, issued_at)
                    }
                }
            })
        } else {
            Task::none()
        }
    }

    /// Whether games come from a remote site at all, as opposed to being
    /// entered by hand. Most callers only need this question; the few that must
    /// tell the official Portal from a third-party site match on `source`.
    fn uses_remote(&self) -> bool {
        !matches!(self.source, GameSource::Manual)
    }

    /// The team names the score-confirmation page shows for `game_number`. None for a manual
    /// game, whose number can match a game of a schedule that is still loaded. From the source
    /// and event in use, never the ones staged in Settings, which can still be open underneath.
    fn confirm_page_names(&self, game_number: &str) -> BlackWhiteBundle<Option<String>> {
        match &self.current_event_id {
            Some(event_id) if self.uses_remote() => known_game_names(
                self.schedule.as_ref().map(|schedule| &schedule.games),
                self.events
                    .get(self.source, event_id)
                    .and_then(|event| event.teams.as_ref()),
                game_number,
            ),
            _ => BlackWhiteBundle::default(),
        }
    }

    /// The timing the main page and Game info show: the config for the Current
    /// row, and the Game Block for the Next row.
    ///
    /// The `tm` guard lives only inside this call, so callers can lock `tm` again
    /// in the same expression (the mutex is not reentrant).
    fn displayed_timing(&self) -> (Cow<'_, GameConfig>, Duration) {
        let tm = self.tm.lock();
        let next_game = tm.next_game_info().as_ref();
        (
            displayed_game_config(self.snapshot.current_period, next_game, &self.config.game),
            upcoming_game_config(next_game, &self.config.game).game_block,
        )
    }

    /// The source reads should resolve against: the one staged in the editor
    /// while it is open, the committed one otherwise.
    ///
    /// The editor previews the staged source, which is the same rule `view()`
    /// already applies to the staged *event* id — the pickers have to show what
    /// the operator is choosing, not what is committed. Writes do not follow
    /// this: `commit_source` is the only thing that moves the committed source.
    fn active_source(&self) -> GameSource {
        self.edited_settings
            .as_ref()
            .map_or(self.source, |edited| edited.source)
    }

    /// The source a site-scoped reply should resolve against. See
    /// `reply_source` for the rule; this only supplies the two inputs.
    fn reply_source(&self) -> GameSource {
        reply_source(
            self.source,
            self.edited_settings.as_ref().map(|edited| edited.source),
        )
    }

    /// Commit an applied source: the live field, the saved field so a relaunch
    /// comes back on the same source, and — for a real remote — the one to
    /// return to when MANUAL is switched off again.
    ///
    /// Only a real remote is remembered: applying MANUAL leaves the previous
    /// choice standing, which is the whole point of keeping it separately.
    fn commit_source(&mut self, source: GameSource) {
        self.source = source;
        self.config.source = source;
        match source {
            GameSource::Portal => self.config.remembered_remote = RemoteSource::Portal,
            GameSource::Custom => self.config.remembered_remote = RemoteSource::Custom,
            GameSource::Manual => {}
        }
        // Keep the engine's view of linkage in step with the app's, at the one
        // choke point where the live source is committed, so the two cannot
        // drift. Linked, the engine refuses to name a next game it was never
        // given; unlinked (manual), it resumes its own numbering.
        self.tm.lock().set_schedule_linked(self.uses_remote());
    }

    /// The site this refbox is configured for, in the form a link note records it.
    ///
    /// Manual answers `Portal`: a manual refbox has no site of its own, and a Portal
    /// note restoring into one is the existing behaviour that brings a relaunched
    /// link back up. A custom site answers with its configured address, which
    /// includes the event — so comparing it to a note's site asks "same site and
    /// same event?" in one comparison.
    fn note_site(&self) -> NoteSite {
        if self.source == GameSource::Custom {
            NoteSite::Custom {
                address: self.config.custom_site.url.clone(),
            }
        } else {
            NoteSite::Portal
        }
    }

    /// Commit a whole [`LinkSelection`].
    ///
    /// Every APPLY path that carries the operator's selections forward goes
    /// through here — including the ones that detour via a confirmation page —
    /// so that no such path can commit part of the set and silently drop the
    /// rest.
    ///
    /// The one deliberate exception is the `RestartAndApply` arm of a portal
    /// tenant switch, which commits `source` inline and forces `event_id` to
    /// `None` rather than carrying the selections over: it is unpinning the old
    /// tenant, so the court and schedule it would copy belong to an event that
    /// is being abandoned. That arm always ends in a restart, and `decide_restore`
    /// refuses a saved note from the other portal, so the dropped fields cannot
    /// be re-adopted on the way back up. A fifth field added to `LinkSelection`
    /// would need a decision there rather than an automatic copy.
    fn commit_link_selection(&mut self, selection: LinkSelection) {
        let LinkSelection {
            source,
            event_id,
            court,
            schedule,
        } = selection;
        // The anchor describes the last game played on one particular event and
        // court (decision 25), so it cannot outlive a change to either. Cleared
        // here rather than at each caller because this is the one funnel every
        // APPLY path goes through, and it must read the outgoing event/court
        // before the writes below replace them. `LinkSelection::manual()` carries
        // `None`/`None` — the portal going off entirely — which compares unequal
        // whenever there was a live event or court for the anchor to describe.
        self.clear_anchor_if_event_or_court_changing(&event_id, &court);
        self.commit_source(source);
        // Route through set_current_event_id so portal_event_id stays in sync
        // (ADR 011 amendment 2026-04-23 dormant-until-linked).
        self.set_current_event_id(event_id);
        self.current_court = court;
        self.schedule = schedule;
        self.refresh_court_schedule();
    }

    /// The site an Apply would leave the refbox pointed at, given the source
    /// and saved address it is about to commit. `None` means "no change".
    fn target_after_apply(
        &self,
        source: GameSource,
        mode: Mode,
        custom_site: &CustomSite,
    ) -> Option<SiteTarget> {
        site_target(source, mode, custom_site, self.require_https)
            .filter(|target| *target != self.current_site)
    }

    /// The different site this page's APPLY would move to, if it moves at all.
    ///
    /// Both controls that can repoint the refbox are covered: the source
    /// buttons, and the SITE address itself. The SITE editor is only reachable
    /// with CUSTOM chosen, so the address it commits is the one about to be
    /// used whether or not CUSTOM has been applied on the Game page yet —
    /// which is what lets the schedule and teams be fetched from it.
    fn pending_site_change(&self, page: ConfigPage) -> Option<SiteTarget> {
        let edited = self.edited_settings.as_ref()?;
        match page {
            ConfigPage::CustomSite(_) => {
                self.target_after_apply(GameSource::Custom, edited.mode, &edited.custom_site)
            }
            ConfigPage::Game | ConfigPage::App => {
                self.target_after_apply(edited.source, edited.mode, &edited.custom_site)
            }
            _ => None,
        }
    }

    /// Act on a choice made on the results-waiting warning.
    fn results_waiting_selected(
        &mut self,
        pending: PendingSwitch,
        selection: ConfirmationOption,
    ) -> Task<Message> {
        match selection {
            ConfirmationOption::SeeQueuedResults => {
                // Closing the detail page brings the operator back here, to
                // the Settings page they were switching from.
                self.portal_detail_return =
                    Some(PortalDetailReturn::Settings(pending.return_page()));
                self.app_state = AppState::PortalDetailPage { scroll_index: 0 };
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            ConfirmationOption::SwitchAnyway => {
                // The clock kept running while the warning was up, so a game
                // may have started since. Re-check FIRST, with the results
                // treated as already gone, so a switch that would now be
                // refused discards nothing.
                let game_in_progress = self.tm.lock().current_period() != GamePeriod::BetweenGames;
                let refused = match pending {
                    PendingSwitch::Tap(_) => {
                        source_tap_outcome(game_in_progress, false, false)
                            == SourceTapOutcome::RefusedByGame
                    }
                    PendingSwitch::Apply(page) => {
                        let (moves_site, changes_source) = self.apply_switch_facts(page);
                        apply_guard(moves_site, changes_source, game_in_progress, false)
                            == ApplyGuard::RefusedByGame
                    }
                };
                if refused {
                    self.app_state = AppState::ConfirmationPage(
                        ConfirmationKind::SiteLockedByGame(pending.return_page()),
                    );
                    trace!("AppState changed to {:?}", self.app_state);
                    return Task::none();
                }
                // `discard_all_queued` logs each item it discards.
                if let Err(e) = self.portal_manager.discard_all_queued() {
                    error!(
                        "could not discard the waiting results, so the switch was not made: {e}"
                    );
                    return Task::none();
                }
                match pending {
                    PendingSwitch::Tap(target) => {
                        self.app_state = AppState::EditGameConfig(ConfigPage::Game);
                        trace!("AppState changed to {:?}", self.app_state);
                        self.switch_to_source(target)
                    }
                    PendingSwitch::Apply(page) => {
                        // Back through the APPLY handler, which now finds
                        // nothing waiting and applies exactly the staged edits
                        // — including any confirmation it raises as usual.
                        self.app_state = AppState::EditGameConfig(page);
                        trace!("AppState changed to {:?}", self.app_state);
                        self.update(Message::ApplyConfigPage(page))
                    }
                }
            }
            // GO BACK, and anything else: nothing was committed, so return to
            // the page with the edit still staged.
            _ => {
                self.app_state = AppState::EditGameConfig(pending.return_page());
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
        }
    }

    /// What an APPLY on `page` would do to the source and site, as
    /// `(moves_site, changes_source)`, for `apply_guard`.
    ///
    /// `moves_site` covers both controls that can repoint the refbox: a
    /// pending site change, and the SITE editor's APPLY committing CUSTOM. That
    /// APPLY is offered whether or not the address was edited, so an operator
    /// whose event was cleared — the path back from MANUAL — can get onto their
    /// site again. It can therefore commit a source change with no repoint
    /// attached, which `pending_site_change` alone would wave through.
    ///
    /// `changes_source` is any change to the committed source from the Game or
    /// App page, which includes MANUAL GAMES — a switch that moves no site but
    /// still strands any results waiting to be sent.
    fn apply_switch_facts(&self, page: ConfigPage) -> (bool, bool) {
        let commits_custom_source =
            matches!(page, ConfigPage::CustomSite(_)) && self.source != GameSource::Custom;
        let moves_site = self.pending_site_change(page).is_some() || commits_custom_source;
        let changes_source = matches!(page, ConfigPage::Game | ConfigPage::App)
            && self
                .edited_settings
                .as_ref()
                .is_some_and(|edited| edited.source != self.source);
        (moves_site, changes_source)
    }

    /// Point the live client at `target`, with no restart.
    ///
    /// Building a fresh client rather than editing the old one is required, not
    /// stylistic: whether TLS is demanded is fixed on the HTTP client when it is
    /// created. The new client is assigned *through* the existing shared handle
    /// rather than replacing it, so the background retry task — which holds a
    /// clone of that handle — sends to the new site too. A request already in
    /// flight is unaffected: every call locks, builds its request, releases the
    /// lock and only then awaits, so it completes against the site it was
    /// addressed to.
    fn repoint_client(&mut self, target: SiteTarget) {
        let Some(shared) = self.uwhportal_client.as_ref() else {
            // No client at all means the refbox started in degraded mode (only
            // reachable from a bad https-only config). There is no background
            // task to hand a new client to, so this needs a restart, not a swap.
            error!("{}", no_client_log_line(&target));
            return;
        };
        let Some(new_client) = build_site_client(&target) else {
            return;
        };
        info!("{}", repoint_log_line(&target));
        self.current_site = target;
        // The new client and the key view that belongs to it, installed together under both
        // locks in the reader's order (keys, then client). `UwhPortalIo::request_for` takes the
        // same two the same way round: published separately, it could read the departed site's
        // key between the two acquisitions and put it on the client already pointing at the new
        // site, which is precisely the cross-site leak the store exists to prevent.
        {
            // why this cannot panic: `unwrap_or_else(into_inner)` keeps a poisoned lock usable,
            // and neither the assignment nor `publish` can panic while they are held.
            let mut keys = self
                .portal_access_keys
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut client = shared
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *client = new_client;
            // Under the client lock, with the swap: `request_for` checks the counter under this
            // lock, so no post handed over for the departed site can be built on the new client.
            self.portal_manager.note_site_moved();
            keys.publish(
                published_site(&self.current_site),
                self.config.access_keys.clone(),
            );
        }
        // Only here. The two early returns above leave the client exactly where
        // it was, so replies in flight are still from the site the refbox is on
        // and must NOT be invalidated. (Same asymmetry `1f4bdc62` fixed for the
        // portal fetch; keep the two consistent.)
        self.site_generation = self.site_generation.wrapping_add(1);
        self.token_check = self.token_check.wrapping_add(1);
        self.event_fetch_retries.clear();
        self.events.forget_unreachable_schedules();
        // The remembered game, and a schedule that arrived with Settings open, belonged to the
        // site being left. Two custom sites can use the same event id, so the event alone does
        // not show that the site changed.
        self.pending_restore_game = None;
        self.schedule_arrived_in_settings = false;
    }

    /// Publish the site and the key store to the background uploader.
    ///
    /// The background task resolves a key per call -- the linked event's for its health probe, the
    /// item's own for each queued result -- so it needs the store, not a pre-loaded credential.
    /// This is the whole of the foreground's involvement with what the background sends.
    ///
    /// Called wherever the site or the store changes. It is deliberately *not* called when the
    /// operator merely links or unlinks an event: a result queued for an event is still that
    /// event's to deliver, so dropping to manual games when the network dies must not strand it.
    fn publish_access_keys(&self) {
        // why this cannot panic: `unwrap_or_else(into_inner)` keeps a poisoned lock usable, and
        // nothing here can panic while holding it.
        self.portal_access_keys
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .publish(
                published_site(&self.current_site),
                self.config.access_keys.clone(),
            );
    }

    /// Re-seed the ACCESS TOKEN indicator after the refbox has been pointed at
    /// a different site.
    ///
    /// Without this the row keeps the verdict it reached about the *previous*
    /// site, which is worse than saying nothing: the credential is per-site, so
    /// a green verified state earned from the portal would sit above a third-party site the
    /// refbox has never authenticated to. Mirrors the seeding done when the
    /// settings editor is opened.
    fn refresh_token_indicator(&mut self) -> Task<Message> {
        self.check_token_row(self.current_event_id.clone())
    }

    /// Check the key again for the event Settings is showing, after something left the
    /// ACCESS TOKEN row saying nothing true about it: a login that brought no key, or
    /// going back to an event picked earlier.
    fn refresh_shown_token(&mut self) -> Task<Message> {
        match self.edited_settings.as_ref() {
            Some(edited) => self.check_token_row(edited.current_event_id.clone()),
            None => Task::none(),
        }
    }

    /// [`Self::refresh_shown_token`] after a login for `event` brought no key. Does
    /// nothing if Settings has since moved to another event.
    fn refresh_token_after_failed_login(&mut self, event: &EventId) -> Task<Message> {
        let shown = self
            .edited_settings
            .as_ref()
            .and_then(|edited| edited.current_event_id.as_ref());
        if shown == Some(event) {
            self.refresh_shown_token()
        } else {
            Task::none()
        }
    }

    /// Set the ACCESS TOKEN row for `event` and start the check that settles it.
    fn check_token_row(&mut self, event: Option<EventId>) -> Task<Message> {
        // Asked of the store, for the site the refbox is now on. The shared client no longer
        // carries a credential of its own -- the background task loads one per call -- so there
        // is nothing there to ask.
        let (status, task) = match event {
            Some(id)
                if self.uwhportal_client.is_some()
                    && key_for_event(&self.config, self.current_site.base_url.expose(), &id)
                        .is_some() =>
            {
                (TokenStatus::Checking, self.check_uwhportal_auth(&id))
            }
            // No key for this site and event, or no event to check one against:
            // the resting state, same as opening the editor in that condition.
            _ => (TokenStatus::Rejected, Task::none()),
        };
        if let Some(ref mut settings) = self.edited_settings {
            settings.token_status = status;
        }
        task
    }

    /// Adopt the event named inside the custom site's URL and pull its teams
    /// and schedule.
    ///
    /// A custom site never calls the event list — its event is named in the URL
    /// — so its entry in the per-source `EventStore` has to be made here. That
    /// entry is not bookkeeping: `RecvTeamsList` and `RecvSchedule` both store
    /// *into* it and log an error when it is missing, and the court picker
    /// reads its court list from it, so without one the court list stays
    /// permanently empty. It is unreachable from the portal's own picker by
    /// construction — `EventStore::selectable` answers `None` for a custom site.
    ///
    /// Safe to call more than once: `EventStore::adopt_custom` keeps the data
    /// already stored when re-adopting the same id, and replaces it outright
    /// when the id differs, so this refreshes rather than discards what has
    /// arrived.
    fn adopt_custom_event(&mut self) -> Task<Message> {
        let parsed = match custom_site::parse_custom_site(&self.config.custom_site.url) {
            Ok(parsed) => parsed,
            Err(e) => {
                // Only reachable from a hand-edited config file: every path that
                // commits a URL validates it first.
                error!("{}", unusable_saved_address_log_line(e, "no event adopted"));
                return Task::none();
            }
        };
        let event_id = parsed.event_id;
        let event_changed = self.current_event_id.as_ref() != Some(&event_id);

        self.events.adopt_custom(Event {
            id: event_id.clone(),
            // Never shown in a picker: a custom site offers no event list, so
            // `EventStore::selectable` answers `None` for it. The id keeps the
            // entry recognisable in a log rather than blank.
            name: event_id.partial().to_string(),
            slug: String::new(),
            // A custom site serves no event-level date range, and the only
            // reader sorts the portal's picker — unreachable for this event.
            // Both ends are set to now rather than invented.
            date_range: DateRange {
                start: time::OffsetDateTime::now_utc(),
                end: time::OffsetDateTime::now_utc(),
            },
            teams: None,
            schedule: None,
            courts: None,
        });

        // A different event invalidates the schedule anchor too: custom sites
        // deliberately reuse portal-style game numbering, so a `last_played`
        // carried over from the previous site would still name a real game —
        // just the wrong one (decision 25). This must run before
        // `set_current_event_id` below commits the new id, or the comparison
        // inside finds old == new and never fires. Mirrors the court value
        // this function is about to commit: cleared with the schedule when
        // the event changes, otherwise left as it is.
        let court_after_adopt = if event_changed {
            None
        } else {
            self.current_court.clone()
        };
        self.clear_anchor_if_event_or_court_changing(&Some(event_id.clone()), &court_after_adopt);

        // Route through set_current_event_id so portal_event_id stays in sync
        // for the background health check (ADR 011 amendment 2026-04-23).
        self.set_current_event_id(Some(event_id.clone()));
        // A different event invalidates the court and game chosen against the
        // previous one — the portal's event picker clears them for exactly this
        // reason (`EditableSettings::select_event`). Left in place, a court from
        // the old event filters the new event's game list down to nothing, and
        // the operator is left staring at an empty SELECT GAME with no
        // explanation. Clearing also lets the single-court auto-adopt fire,
        // which needs `current_court` to be `None`.
        if event_changed {
            self.current_court = None;
            self.schedule = None;
            self.refresh_court_schedule();
            // Custom sites reuse game numbers, so the remembered one would name a
            // different game here. Closing Settings would otherwise act on it.
            self.pending_restore_game = None;
        }
        if let Some(ref mut edits) = self.edited_settings {
            if event_changed {
                edits.select_event(event_id.clone());
            } else {
                edits.current_event_id = Some(event_id.clone());
            }
        }
        info!("Adopted custom site event {}", event_id.full());
        Task::batch(vec![
            self.request_teams_list(event_id.clone()),
            self.request_schedule(event_id),
        ])
    }

    /// Move the refbox onto `target`, clearing the link that belonged to the
    /// site it is leaving.
    ///
    /// The one act behind both paths a source-button tap can take — straight
    /// through when there is nothing to lose, and through the confirmation when
    /// a game is fully linked. Keeping it in one place is what stops the two
    /// from drifting apart.
    ///
    /// This applies ADR 017's 2026-06-23 rule — switching the portal off is a
    /// clean wipe — to a switch between the two remote sources, for the same
    /// reason: a leftover start time from the site the refbox has left, silently
    /// driving the countdown, is confusing.
    ///
    /// The caller's obligation: the game refusal and the results-waiting
    /// warning have already been settled — by the tap's `source_tap_outcome`,
    /// or by SWITCH ANYWAY's re-check — so neither is re-checked here, and the
    /// period is therefore `BetweenGames`.
    fn switch_to_source(&mut self, target: GameSource) -> Task<Message> {
        // 1. The source itself: live, saved so a relaunch comes back here, and
        //    remembered as the remote to return to from MANUAL.
        self.commit_source(target);

        // 2. The live client follows. `target_after_apply` answers `None` both
        //    when the client is already there and when a custom site has no
        //    usable address saved — the second leaves the client where it is
        //    rather than pointing it at nothing, and the operator then types an
        //    address on the SITE page whose APPLY moves it.
        let mode = self.config.mode;
        // Cloned so the immutable borrow of `self.config` ends before
        // `repoint_client` takes `&mut self`. Mirrors the same clone in the
        // `ConfigPage::CustomSite` arm of `ApplyConfigPage`.
        let custom_site = self.config.custom_site.clone();
        if let Some(site) = self.target_after_apply(target, mode, &custom_site) {
            self.repoint_client(site);
        }

        // 3. Clear the link on both sides — what is committed and what the
        //    editor is showing. The selection belonged to the site being left;
        //    carrying it across is the leak this whole change exists to close.
        //    Route through set_current_event_id so portal_event_id stays in sync
        //    for the background health check (ADR 011 amendment 2026-04-23).
        self.set_current_event_id(None);
        self.current_court = None;
        self.schedule = None;
        self.refresh_court_schedule();
        // The player-number grid is otherwise only rewritten at kickoff, so
        // without this it would keep showing the previous site's cap numbers
        // until the next game starts. `clear_portal_selections_to_manual`
        // clears it for exactly this reason when the portal is switched off.
        self.game_rosters = BlackWhiteBundle {
            black: Vec::new(),
            white: Vec::new(),
        };
        // The roster cache behind that grid has to go with it. It is keyed by
        // team id, and a team id is whatever text the server chose to send, so
        // ids collide across sites exactly as event ids do. Two things go wrong
        // if it survives: `rosters_for_game` can seed the grid at the next
        // kickoff from the departed site's entry, and `RecvSchedule` skips
        // fetching any roster it already holds, the next game's two
        // aside — so the stale entry would shadow the real one until its
        // team's next game.
        self.team_rosters.clear();
        // A startup link note that has not been consumed yet named the site the
        // refbox is leaving. Left set, `RecvEventList` would take
        // `pending_restore_schedule` and ask for that event through the live
        // client — the one step 2 has just repointed — sending the old site's
        // event id to the new site; and `pending_restore_game` would later force
        // the old site's game number onto whatever the operator picks here, on
        // the first schedule that arrives once they leave the editor.
        self.pending_restore_game = None;
        self.pending_restore_schedule = None;
        // `commit_source` has already recorded the new remote in `config`; the
        // editor's copy has to follow or the MANUAL GAMES button still offers to
        // return to the source the refbox has left, which leaves one source
        // button highlighted wrongly and the other inert.
        let remembered = self.config.remembered_remote;
        if let Some(ref mut edited) = self.edited_settings {
            edited.source = target;
            edited.remembered_remote = remembered;
            // Clears the staged event, court, schedule and game number, and
            // resets the token indicator to its rejected state. With no event
            // staged the row renders blank and inert either way
            // (`token_row_actionable`), but the flag still matters: it keeps
            // `token_rejected` true, which is what holds the COURT picker
            // greyed until a credential has actually been checked.
            edited.clear_for_remote_switch();
        }

        // 4. The clock and the game number — and NOT the game configuration.
        //    The portal-off path pairs `reset_to_manual_break` with
        //    `set_config`, because it is going manual. Here the refbox stays on
        //    a remote source, so installing a manual game config would silently
        //    overwrite the operator's settings. Calling only this half is the
        //    whole point.
        //
        //    `reset_for_site_switch`, NOT `reset_to_manual_break`: the latter drops
        //    the schedule link so its own `start_clock` is not refused, which would
        //    leave the engine unlinked here while the app is still remote. It would
        //    then resume arithmetic numbering and auto-start a phantom game on the
        //    site just switched to. See that method's own note.
        let linked = self.uses_remote();
        self.tm.lock().reset_for_site_switch(linked, Instant::now());

        // 5. What the new site owes us.
        let mut task = match target {
            // The portal's event list is loaded whatever the source (ADR 017
            // amendment 2026-08-27), so the picker is usable the moment the
            // operator lands on it. Refreshed anyway, and deliberately not
            // conditioned on the previous source: an operator arriving here
            // wants the current list, and a stale one is what sends them to a
            // game that no longer exists.
            //
            // Deliberately NOT guarded on the live client's site, unlike the
            // Custom arm below: `request_event_list` builds its own portal
            // client from `portal_target` rather than using the live one, so it
            // always reaches the portal and cannot be misrouted. Guarding it
            // would only suppress a refresh that would have worked — and it
            // would defeat the ADR 017 amendment above, whose whole point is
            // that this list loads whatever the source.
            GameSource::Portal => self.request_event_list(),
            // A custom site names its event in the URL, so there is nothing to
            // pick — adopt it and pull its teams and schedule. Guarded because
            // step 2 leaves the client where it was when there is no usable
            // address: asking the portal for a custom site's event is the exact
            // mismatch `site_serves` exists to prevent.
            GameSource::Custom => {
                if site_serves(self.current_site.kind, GameSource::Custom) {
                    self.adopt_custom_event()
                } else {
                    Task::none()
                }
            }
            // Not reachable: the two source buttons are the only senders and
            // neither offers Manual. MANUAL GAMES keeps its own staged path.
            GameSource::Manual => Task::none(),
        };

        // 6. The saved credential is per-site, so the verdict the ACCESS TOKEN
        //    row reached about the old site says nothing about this one. After
        //    the adoption above, not before: for a custom site the adoption is
        //    what puts an event there to check the credential against, and
        //    without one this can only answer rejected.
        task = Task::batch(vec![task, self.refresh_token_indicator()]);

        self.persist_config();
        // The note follows whatever the switch left linked. A switch to the
        // portal adopts no event, so this takes its delete branch and a
        // relaunch starts dormant rather than silently re-linking the event
        // that belonged to the site the refbox has left. A switch to a custom
        // site whose address names an event has just adopted it above, so this
        // rewrites the note for that event and a relaunch returns there.
        self.persist_link_session();
        // The switch is committed and cannot be taken back, so the Game page's
        // CANCEL must not offer to put the old source and selection back into
        // the editor. The snapshot comes from the settings in use, so an edit
        // not yet applied stays pending and CANCEL restores the value in use.
        // Game lengths are the exception: see `snapshot_in_use`.
        self.capture_live_snapshot_for(ConfigPage::Game);
        task
    }

    fn check_uwhportal_auth(&mut self, event_id: &EventId) -> Task<Message> {
        self.token_recheck.issued();
        self.token_check = self.token_check.wrapping_add(1);
        // The event comes first: `RecvEventList` starts this check when the list arrives.
        if self.events.awaiting_list(self.active_source()) {
            return Task::none();
        }
        if self.uwhportal_client.is_some() {
            // Carried on the reply, so only the newest check is believed.
            let check = self.token_check;
            // Asked of the store, about *this* event. The shared client's key belongs to the
            // linked event and answers a different question.
            let has_token =
                key_for_event(&self.config, self.current_site.base_url.expose(), event_id)
                    .is_some();
            if !has_token {
                // Never ask a site to vouch for a credential we do not hold.
                // Only the site can enforce a token, and a permissive one
                // answers an unauthenticated probe with `200` — which arrives
                // as a green "Connected" painted over nothing. Report the
                // rejected state here instead, without sending the request.
                return Task::done(Message::RecvTokenStatus(
                    event_id.clone(),
                    TokenStatus::Rejected,
                    check,
                ));
            }
            let Some(client) = client_for_event(&self.current_site, &self.config, event_id) else {
                return Task::done(Message::RecvTokenStatus(
                    event_id.clone(),
                    TokenStatus::Rejected,
                    check,
                ));
            };
            let request = client.verify_token(event_id);
            // Tag the result with the event it was checked for so the handler
            // can drop a late reply for a previously-selected event.
            let event_id = event_id.clone();
            Task::future(async move {
                match request.await {
                    Ok(()) => {
                        info!("Portal token validated");
                        Message::RecvTokenStatus(event_id, TokenStatus::Connected, check)
                    }
                    Err(e) => {
                        error!("Portal token validity check failed: {e}");
                        Message::RecvTokenStatus(event_id, token_status_after_error(e), check)
                    }
                }
            })
        } else {
            Task::none()
        }
    }

    /// Both teams' cap numbers for a scheduled game on this court, read from the
    /// session cache. See `rosters_for_scheduled_game`.
    fn rosters_for_game(&self, game_num: &GameNumber) -> BlackWhiteBundle<Vec<u8>> {
        rosters_for_scheduled_game(
            self.schedule.as_ref(),
            &self.team_rosters,
            self.current_court.as_deref(),
            game_num,
        )
    }

    /// Both teams' cap numbers as the player picker offers them now. The screen
    /// and the team buttons both read this, so they cannot disagree about which
    /// numbers are on a team's list.
    ///
    /// Between games the roster is read live so a roster arriving mid-break
    /// appears; during play the kickoff copy is used as-is, which is also why
    /// this is a Cow rather than an owned clone -- the mid-game path allocates
    /// nothing per frame. See `picker_roster_game`.
    fn picker_rosters(&self) -> Cow<'_, BlackWhiteBundle<Vec<u8>>> {
        match picker_roster_game(&self.snapshot) {
            Some(game_num) => Cow::Owned(self.rosters_for_game(game_num)),
            None => Cow::Borrowed(&self.game_rosters),
        }
    }

    /// Push the selected court's game list into the engine, so a catch-up after the
    /// machine has slept can find the true schedule position. The engine otherwise
    /// knows only about the *next* game and cannot cross a game boundary.
    ///
    /// Called from every site that changes the schedule or the selected court —
    /// including the clears back to manual mode, or a catch-up would place against a
    /// schedule the operator has just disconnected from.
    fn refresh_court_schedule(&self) {
        let (games, unresolved) =
            court_schedule_for(self.schedule.as_ref(), self.current_court.as_deref());

        if !unresolved.is_empty() {
            // ONE line per refresh, however many games are unresolvable. This runs on
            // every schedule receipt — every REFRESH and every periodic portal health
            // check — so a line per game meant a court with 40 of them wrote 40 lines
            // every time, rolling the useful history out of a size-rotated log. Same
            // reason the kickoff roster warning below sits at kickoff rather than in the
            // lookup it is about.
            warn!(
                "{} game(s) on court {:?} have no timing rule and are left out of the \
                 catch-up schedule: {}",
                unresolved.len(),
                self.current_court,
                unresolved.join(", "),
            );
        }

        self.tm.lock().set_court_schedule(games);
    }

    fn handle_game_start(&mut self, new_game_num: &GameNumber) -> Task<Message> {
        // A remembered game exists only to put the operator back where they were at
        // startup. Once a game has actually started, it is stale: leaving it in place
        // lets it fire on the end-of-game schedule refresh hours later and re-adopt an
        // old game, which would silently undo the finished-court state.
        self.pending_restore_game = None;
        // A started game ends the hand pick: the game after it is chosen afresh.
        self.next_game_picked_by_hand = None;

        // Fix this game's rosters now. From here until the next kickoff they do
        // not change: the fetch for the next game's teams below answers mid-game,
        // and one of them may be playing now, but the grid must not move under the
        // operator's hand.
        self.game_rosters = self.rosters_for_game(new_game_num);

        // An empty pin means the grid never appears for this whole game, and the
        // three causes -- no roster fetched, a placeholder team slot, or a game
        // that is not this court's -- look identical on screen. Say which, once,
        // at kickoff. Deliberately here and not in the lookup itself: that runs
        // on every frame while the picker is open, and a warning there would
        // flood the rolling log and roll the useful history away.
        if self.schedule.is_some()
            && self.game_rosters.black.is_empty()
            && self.game_rosters.white.is_empty()
        {
            warn!(
                "No cap numbers pinned for game {new_game_num} (court {:?}); the player grid will \
                 show the number pad for this game",
                self.current_court,
            );
        }

        let mut tasks: Vec<Task<Message>> = Vec::new();

        if self.uses_remote() {
            debug!("Searching for next game info after game {new_game_num}");
            if let (Some(schedule), Some(pool)) = (&self.schedule, &self.current_court) {
                let this_game_start = match schedule.games.get(new_game_num) {
                    Some(g) => g.start_time,
                    None => {
                        error!("Could not find new game's start time (game {new_game_num}");
                        return Task::batch(tasks);
                    }
                };

                let next_game = schedule.next_playable_game_on_court(pool, this_game_start);
                log_skipped_games(
                    schedule,
                    pool,
                    this_game_start,
                    next_game.map(|game| game.start_time),
                );

                let mut tm = self.tm.lock();
                let next_game_number = if let Some(next_game) = next_game {
                    let timing = schedule.get_game_timing(&next_game.number).cloned();
                    let info = NextGameInfo {
                        number: next_game.number.clone(),
                        timing,
                        start_time: Some(next_game.start_time),
                    };
                    tm.set_next_game(info);
                    Some(next_game.number.clone())
                } else {
                    // Definite answer, not a failure: this court's schedule is finished.
                    // Recording it stops the engine guessing another court's game.
                    info!("No games scheduled on court {pool} after game {new_game_num}");
                    tm.set_no_next_game();
                    None
                };
                self.config.game = tm.config().clone();
                // `roster_refresh_tasks` borrows `self`, so the `tm` lock (a
                // borrow of `self.tm`) must be released first.
                drop(tm);

                if let Some(next_game_number) = next_game_number {
                    tasks.extend(self.roster_refresh_tasks(&next_game_number));
                }
            }
        } else {
            debug!("Skipped next game info search after game {new_game_num}");
        }

        Task::batch(tasks)
    }

    /// Re-pull both teams' rosters for an upcoming game. Fired at the kickoff of
    /// the previous game so the fetch has the whole break to land rather than
    /// the instant of the next start. A failure changes nothing: the fetch
    /// reports `NoAction` and the cached copy stands.
    fn roster_refresh_tasks(&self, game_num: &GameNumber) -> Vec<Task<Message>> {
        self.schedule
            .as_ref()
            .map(|schedule| teams_in_game(schedule, game_num))
            .unwrap_or_default()
            .into_iter()
            .map(|id| self.request_team_roster(id))
            .collect()
    }

    fn handle_game_end(&mut self, game_number: &GameNumber) -> Task<Message> {
        let mut tasks = vec![];
        if self.uses_remote() {
            // Copy everything needed out from under the lock: the recorded result's own
            // game number, its scores, and its stats JSON.
            let recorded = {
                let tm = self.tm.lock();
                tm.last_game_info()
                    .map(|info| (info.game_number.clone(), info.scores, info.stats.as_json()))
            };

            match recorded {
                Some((recorded_game, scores, stats))
                    if recorded_result_matches_ended_game(Some(&recorded_game), game_number) =>
                {
                    info!("Game ended, scores: {scores:?} stats were: {stats:?}");

                    let scheduled_start = self
                        .schedule
                        .as_ref()
                        .and_then(|s| s.games.get(game_number))
                        .map(|g| g.start_time);
                    let (anchor, anchor_start) = anchor_after_game_end(
                        Some(&recorded_game),
                        game_number,
                        scheduled_start,
                        (self.last_played.clone(), self.last_played_start),
                    );
                    self.last_played = anchor;
                    self.last_played_start = anchor_start;

                    if let Some(event_id) = self.current_event_id.clone() {
                        let event_id_str = event_id.full().to_string();
                        tasks.push(self.request_schedule(event_id));
                        if game_number.is_empty() {
                            warn!("Game ended with no game number; not posting to the portal");
                        } else if let Err(e) = self.portal_manager.enqueue_game_end(
                            event_id_str,
                            game_number.to_string(),
                            scores.black,
                            scores.white,
                            stats,
                        ) {
                            error!("portal_manager.enqueue_game_end failed: {e}");
                        }
                    } else {
                        error!("Missing current event id to handle game end");
                    }
                }
                Some((recorded_game, _, _)) => {
                    warn!(
                        "Clock left game {game_number} without a result being recorded for it \
                         (the newest recorded result belongs to game {recorded_game}); nothing \
                         sent to the portal"
                    );
                }
                None => {
                    warn!(
                        "Clock left game {game_number} with no recorded result available; \
                         nothing sent to the portal"
                    );
                }
            }

            // Write the anchor down now. Acceptance criterion 2 closes and reopens
            // the app seconds after the last game ends; the health-tick heartbeat
            // that normally refreshes the note is ~5 minutes away. Kept inside
            // `uses_remote()`: outside it, manual mode would reach
            // `persist_link_session`, whose not-linked branch deletes the note —
            // a delete reachable from the game-clock path for no benefit.
            self.persist_link_session();
        }

        Task::batch(tasks)
    }

    /// Update `current_event_id` and mirror the new value into the
    /// `portal_event_id` shared handle so the background portal-health
    /// task sees it on its next tick. Every per-page apply that writes
    /// `current_event_id` should route through this so the tile's
    /// `verify_token` leg reflects the operator's actual event selection
    /// (ADR 011 amendment 2026-04-23, dormant-until-linked).
    fn set_current_event_id(&mut self, new: Option<EventId>) {
        #[cfg(debug_assertions)]
        let new_is_some = new.is_some();
        // A game picked by hand belongs to the event it was picked from.
        if self.current_event_id != new {
            self.next_game_picked_by_hand = None;
        }
        self.current_event_id = new.clone();
        // why this cannot panic: the guarded data is a plain `Option`
        // and no writer panics while holding the guard; a poisoned
        // mutex just returns the previous value, which we then
        // overwrite.
        *self
            .portal_event_id
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = new;
        // Must run after the event is published: the scramble exists to exercise
        // token *rejection*, and its own log line says the replacement
        // happens "after event linked" -- so the scramble has to have the
        // last word, or the debug flag would silently stop doing its job.
        // The `is_empty` guard matters: after an upgrade the store is empty until the first
        // login, and spending the one-shot flag there would replace nothing, then exercise the
        // *missing key* path rather than the rejection path the flag exists for.
        #[cfg(debug_assertions)]
        if self.scramble_token_pending && new_is_some && !self.config.access_keys.is_empty() {
            // Scrambles the *published* store only, not `config.access_keys`. The background
            // task loads a key per call from the published view, so this is what makes its probe
            // exercise rejection; replacing the client's token instead would be overwritten
            // before the next probe.
            //
            // Known limitation, deliberate: the settings ACCESS TOKEN row reads the config, so it
            // stays green while the background probe goes red, and the next repoint or login
            // republishes the real keys and undoes this. Scrambling the config itself would risk
            // `persist_config` writing a scrambled key to the operator's settings file, which is
            // not a trade worth making for a debug flag.
            let scrambled: Vec<_> = self
                .config
                .access_keys
                .iter()
                .map(|k| crate::config::AccessKey {
                    site: k.site.clone(),
                    event: k.event.clone(),
                    // A literal printable-ASCII key, so the check cannot refuse it; this is the
                    // debug scramble path, not an operator's key.
                    key: "invalid-debug-token".to_string(),
                })
                .collect();
            // why this cannot panic: see `publish_access_keys`.
            self.portal_access_keys
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .publish(published_site(&self.current_site), scrambled);
            warn!(
                "UWH_PORTAL_SCRAMBLE_TOKEN: background key view scrambled after event linked \
                 (settings row still reads the real config; republished on the next repoint)"
            );
            self.scramble_token_pending = false;
        }
    }

    /// Write or delete `portal_link.json` to reflect the current live link.
    /// Linked (portal on + an event selected) → write a note stamped now so a
    /// relaunch or short shutdown can re-establish the link. Not linked →
    /// delete any existing note. Errors are logged, never fatal: a failed note
    /// write only means a future restart won't auto-relink.
    fn persist_link_session(&self) {
        use crate::portal_manager::link_session::{self, LinkSessionFile};
        if self.uses_remote() {
            if let Some(event_id) = self.current_event_id.clone() {
                // The game the operator is on, taken from the live engine — see
                // `link_note_game` for why the cached snapshot cannot be trusted
                // here, and why "I don't know yet" must not be written down.
                let game_number = match link_note_game(&self.tm.lock()) {
                    LinkNoteGame::Write(game_number) => game_number,
                    // Nothing is known yet, so there is nothing worth saying.
                    // Returning leaves the existing note untouched — including a
                    // mid-event resume point we would otherwise wipe seconds
                    // before the schedule arrives to confirm it.
                    LinkNoteGame::Unknown => return,
                };
                let note = LinkSessionFile {
                    version: LinkSessionFile::CURRENT_VERSION,
                    event_id,
                    court: self.current_court.clone(),
                    current_game: game_number,
                    last_played: self.last_played.clone(),
                    last_played_start: self.last_played_start,
                    mode: self.config.mode,
                    // Written from the committed source, so the note this session
                    // leaves behind is one the next startup will accept.
                    site: self.note_site(),
                    last_active: time::OffsetDateTime::now_utc(),
                };
                if let Err(e) = link_session::save(&self.config_dir, &note) {
                    error!("Failed to write portal_link.json: {e}");
                }
                return;
            }
        }
        if let Err(e) = link_session::delete(&self.config_dir) {
            error!("Failed to delete portal_link.json: {e}");
        }
    }

    /// Clear the last-played anchor when an Apply is about to repoint the live
    /// event or court. Must be called against the live values, before the new
    /// ones are committed: the anchor is per-event and per-court, and a
    /// carried-over anchor points at a real but wrong game and looks entirely
    /// plausible (decision 25).
    fn clear_anchor_if_event_or_court_changing(
        &mut self,
        new_event_id: &Option<EventId>,
        new_court: &Option<String>,
    ) {
        if self.current_event_id != *new_event_id || self.current_court != *new_court {
            self.last_played = None;
            self.last_played_start = None;
        }
    }

    fn apply_app_options(&mut self) -> Option<ConfirmationKind> {
        // The operator has made their own choice; the remembered game is spent.
        // First statement deliberately: reaching this function at all means APPLY
        // was pressed, so the note is spent whichever branch runs below —
        // including the ones that return early to raise a confirmation page.
        self.pending_restore_game = None;

        let edited = self.edited_settings.as_ref()?;
        // Snapshot the fields we need so the immutable borrow on
        // `edited_settings` ends before we call `set_current_event_id`
        // (which takes `&mut self`).
        let source = edited.source;
        let mode = edited.mode;

        // Cross-portal Mode change requires explicit confirmation and an app
        // restart. Raise the confirmation before committing any fields so that
        // cancelling rolls back the entire Apply (Option A semantics, matching
        // GameConfigChangedFromApply). The commit happens in the RestartAndApply
        // branch of the confirmation handler, which calls the same
        // `commit_app_toggles` used below so the two cannot drift.
        if crosses_portal(self.config.mode, mode) {
            return Some(ConfirmationKind::PortalTenantSwitch {
                from_mode: self.config.mode,
                to_mode: mode,
                source,
            });
        }

        // This is the second commit site for `current_event_id` / `current_court`
        // / `schedule` — `apply_game_options` is the first. The ownership check
        // is NOT here because a switch leaves those fields staged: it no longer
        // does, `switch_to_source` clears them. It is here because more than one
        // site commits these fields and each must vouch for them independently,
        // and because `owns` alone cannot prove provenance — custom sites are
        // required to reuse portal event numbering, so the same id resolves in
        // either store, which is why it is ANDed with `site_serves`. Without this guard: commit Custom, stage
        // Portal on the Game page, APPLY there (which correctly nulls the commit
        // because the selection isn't owned), then reopen App Options and APPLY
        // again — that second Apply would re-commit the still-staged custom event
        // id under Portal and write it into portal_link.json as a Portal link,
        // sending the real UWH Portal a request for an event only the operator's
        // own server has. Mirrors `selection_owned` in `apply_game_options`.
        let client_serves_staged = site_serves(self.current_site.kind, source);
        let selection_owned =
            self.events.owns(source, edited.current_event_id.as_ref()) && client_serves_staged;
        // Three cases, and the last is the fix for a link-losing bug.
        //
        //   owned         -> commit the staged selection.
        //   staged Manual -> clear it; going manual means there is no link.
        //   otherwise     -> LEAVE THE COMMITTED LINK ALONE.
        //
        // That last arm used to null all three fields. `owns` is a store lookup,
        // so it answers false for a perfectly good saved event whenever the
        // portal event list has not loaded — a Pi whose wifi comes up after
        // refbox starts, with a link note restored at startup. An APPLY for any
        // unrelated App toggle then wiped the committed link, and
        // `persist_link_session` took its delete branch and removed
        // portal_link.json with it. Declining to commit keeps an unowned
        // selection out of the committed state just as effectively, without
        // destroying one that is already there and correct.
        //
        // Built while `edited` is still borrowed, because `commit_link_selection`
        // takes `&mut self`. `LinkSelection::manual()` fits the Clear arm exactly:
        // that arm only fires when the source being applied IS Manual.
        let commit_link = match link_commit(selection_owned, source) {
            LinkCommit::Staged => Some(LinkSelection::from_edited(edited)),
            LinkCommit::Clear => Some(LinkSelection::manual()),
            LinkCommit::Leave => None,
        };

        // Committed here, while `edited` is still borrowed, so the eight toggles
        // need no per-field locals. `config` and `edited_settings` are disjoint
        // fields, so this mutable borrow and the immutable one above coexist.
        let hide_time_changed = commit_app_toggles(&mut self.config, edited);

        // No manual-switch handling here, deliberately. This page has no source
        // control — its only cycle is App Mode (Hockey/Rugby/BeepTest) — and the
        // MANUAL GAMES button lives on the Game page, where the change is staged
        // and applied. A staged source cannot be carried here either: the Game
        // page's only exits are its own APPLY and a Cancel whose
        // `revert_from_snapshot` restores `source` from `PageEntrySnapshot::Game`.
        // So `edited.source` always equals the committed source by the time this
        // runs, and a guard on "remote now, Manual staged" asks for both at once.
        //
        // This branch previously carried ~30 lines doing exactly that, including a
        // clock restart. Removed 2026-09-04 after findings 3 and 4 of the review
        // were traced to a path the UI has never offered — not on master, and not
        // on this branch's own original base. Switching to manual is handled where
        // it can actually happen: `apply_game_options`, which raises
        // `SwitchToManualFromApply` mid-game and resets via `reset_to_manual_break`.

        match commit_link {
            Some(link) => self.commit_link_selection(link),
            // Leave: commit the source, but do NOT touch the committed link.
            // Nulling it here destroyed a restored link whenever the portal
            // event list had not loaded.
            None => self.commit_source(source),
        }

        self.config.mode = mode;
        // `hide_time` is mirrored to the update server, which the pure helper
        // cannot do — so notify here, and only when it actually changed.
        // Bounded channel with one message per Apply from the GUI loop, so it
        // cannot be full; Closed means the update-server task is gone
        // (application-fatal), matching the other unwrap sites.
        if hide_time_changed {
            self.update_sender
                .set_hide_time(self.config.hide_time)
                .unwrap();
        }
        None
    }

    fn apply_display_options(&mut self) {
        let Some(edited) = self.edited_settings.as_ref() else {
            return;
        };
        self.config.hardware.white_on_right = edited.white_on_right;
        self.config.hardware.brightness = edited.brightness;
        self.config.front_display_layout = edited.front_display_layout;
        // A real LED panel always renders Default; mirror the button's gating so
        // Apply never pushes a full-screen layout to the hardware path.
        let effective = if self.has_led_panel {
            crate::sim_frame::FrontDisplayLayout::Default
        } else {
            edited.front_display_layout
        };
        // Same bounded channel as set_hide_time: one message per Apply from the
        // GUI loop, so it cannot be full; Closed means the update-server task is
        // gone (application-fatal), matching the existing unwrap at that site.
        self.update_sender.set_layout(effective).unwrap();
    }

    fn apply_sound_options(&mut self) {
        let Some(edited) = self.edited_settings.as_ref() else {
            return;
        };
        self.config.sound = edited.sound.clone();
        self.sound.update_settings(self.config.sound.clone());
    }

    fn apply_remote_options(&mut self) {
        let Some(edited) = self.edited_settings.as_ref() else {
            return;
        };
        self.config.sound.remotes = edited.sound.remotes.clone();
        self.sound.update_settings(self.config.sound.clone());
    }

    /// Clear the on-screen portal selections back to a fresh manual slate.
    ///
    /// The TM-side reset (clock + next-game) is done separately by the caller via the
    /// engine routines (`reset_to_manual_break` / `clear_portal_next_game`).
    /// Does NOT clear `config.uwhportal.token` (no logout).
    /// The `manual_config` parameter is the `GameConfig` that should be persisted as the
    /// active game config; pass it in as a snapshot captured before the `edited` borrow
    /// ends (mirrors the borrow choreography of the config-change branch).
    fn clear_portal_selections_to_manual(&mut self, manual_config: GameConfig) {
        self.commit_link_selection(LinkSelection::manual());
        // The Using-UWH-Portal setting is now off, which the player-grid design
        // spec lists as an unconditional number-pad condition. `game_rosters` is
        // otherwise only written at kickoff, so without this the grid would keep
        // showing the previous event's numbers until the next kickoff.
        self.game_rosters = BlackWhiteBundle {
            black: Vec::new(),
            white: Vec::new(),
        };
        self.config.game = manual_config;
        self.persist_config();
        // Delete the saved portal-link note now that the portal is off, so a
        // later restart starts dormant instead of silently re-linking the old
        // event. Mirrors the Apply path's `persist_config(); persist_link_session();`
        // pairing: the mid-game switch-to-manual confirmation returns early into
        // a ConfirmationPage and never reaches that Apply-path call, so without
        // this the note would survive and the restore on next launch would turn
        // the portal back on (finding H3). With the portal now off and no event
        // selected, `persist_link_session` takes its delete branch.
        self.persist_link_session();
    }

    /// Show the number now in use on the GAME tile, once a switch to manual games
    /// is applied. Call it after `clear_portal_selections_to_manual`: until that
    /// drops the schedule link, the engine may name no next game. Locks `self.tm`,
    /// so never call it while a `tm` guard is held.
    fn stage_live_game_number(&mut self) {
        let number = live_game_number(&self.tm.lock());
        if let Some(edited) = self.edited_settings.as_mut() {
            edited.game_number = number;
        }
    }

    /// Commit the staged court count: to the settings file, and to the engine as
    /// the game-number step.
    ///
    /// Called from the three places a Game-page commit actually succeeds -- the
    /// Apply handler, once `apply_game_options` has returned without raising a
    /// confirmation, and the two confirmation handlers, for any selection that
    /// is not an abandonment.
    ///
    /// Deliberately NOT called ahead of those gates. Every way out of settings
    /// other than Apply would then leave an abandoned court count committed:
    /// both discard arms, page Cancel, GO BACK followed by a Cancel, and the
    /// Settings back button, which drops the edit buffer without reverting at
    /// all. Compensating on each of those is the drift `commit_app_toggles`
    /// exists to prevent.
    ///
    /// The confirmation handlers ask whether the selection is an abandonment
    /// rather than listing the arms that commit, so an arm added later commits
    /// by default instead of silently dropping the setting.
    fn commit_court_count(&mut self) {
        let Some(courts) = self.edited_settings.as_ref().map(|edited| edited.courts) else {
            return;
        };
        self.config.courts = courts;
        self.tm
            .lock()
            .set_game_number_step(self.config.courts_in_use() as u32);
    }

    /// Commit the Game-Options slice (game config + game number) to the live state.
    ///
    /// Returns `Some(ConfirmationKind)` when a safety gate fires (uwhportal-incomplete,
    /// game-config change mid-game, or game-number change mid-game) — the caller must
    /// route into a ConfirmationPage. Returns `None` when the commit happened directly
    /// (or there was nothing to commit).
    ///
    /// Unlike `apply_settings_change`, this does NOT clear `edited_settings` and does
    /// NOT touch other slices — the user is still inside settings and may have unrelated
    /// edits to commit on other pages.
    fn apply_game_options(&mut self) -> Option<ConfirmationKind> {
        // The operator has made their own choice; the remembered game is spent.
        // First statement deliberately: reaching this function at all means APPLY
        // was pressed, so the note is spent whichever branch runs below —
        // including the ones that return early to raise a confirmation page.
        self.pending_restore_game = None;

        let edited = self.edited_settings.as_ref()?;

        // A store hit alone does not prove the selection came from the site the
        // client is actually pointed at — event ids collide across sites — so
        // `selection_owned` also requires the client to currently serve the
        // staged source.
        let client_serves_staged = site_serves(self.current_site.kind, edited.source);
        let selection_owned = self
            .events
            .owns(edited.source, edited.current_event_id.as_ref())
            && client_serves_staged;
        if game_apply_blocked(edited, selection_owned) {
            return Some(ConfirmationKind::UwhPortalIncompleteFromApply);
        }

        // Already in manual games: a blank number means nobody typed one, so fill
        // in the one in use. Written back, so the branches below and the
        // confirmation handlers all read a real number.
        let mut tm = self.tm.lock();
        if self.source == GameSource::Manual && edited.source == GameSource::Manual {
            let live = live_game_number(&tm);
            let edited = self.edited_settings.as_mut()?;
            edited.game_number = staged_or_live_number(&edited.game_number, &live);
        }
        let edited = self.edited_settings.as_ref()?;

        // Detect the ON→OFF portal transition.  At function entry `self.uses_remote()`
        // still holds the prior committed value, so a true→false change means the
        // operator just switched the portal toggle off.
        let switching_to_manual = self.uses_remote() && !edited.uses_remote();
        if switching_to_manual {
            if tm.current_period() != GamePeriod::BetweenGames {
                // Mid-game: surface the confirmation page; Task 4 will handle the actions.
                return Some(ConfirmationKind::SwitchToManualFromApply);
            }
            // Between games: commit the clean manual slate directly, keeping only a
            // game number typed since MANUAL GAMES was switched on.
            // Safety: BetweenGames checked above; set_config only errors when a game is
            // in progress, so this path is unreachable.
            tm.set_config(edited.config.clone()).unwrap();
            let now = Instant::now();
            tm.reset_to_manual_break(now);
            use_manual_number(&mut tm, &edited.game_number);
            // Snapshot the config we need before dropping the `edited` borrow so we can
            // call `&mut self` methods below (mirrors the existing config-change branch at
            // ~line 1049).
            let manual_config = edited.config.clone();
            std::mem::drop(tm);
            self.clear_portal_selections_to_manual(manual_config);
            self.stage_live_game_number();
            return None;
        }

        // The `!selection_owned` arm just below is unreachable today:
        // `game_apply_blocked` now returns true whenever `uses_remote() &&
        // !selection_owned`, and this function already returned early on
        // that a few lines up, so a bare remote-to-remote switch never
        // reaches here. It stays anyway as a defensive fallback, not dead
        // code to delete — if that gate is ever loosened, `edited.schedule`
        // on such a switch still belongs to the site the refbox has not
        // moved to yet, and reading game timing out of it would commit the
        // other source's period lengths, breaks, and overtime/sudden-death
        // settings as this game's live config — the same leak the ownership
        // check exists to stop, just reached through `new_config` instead of
        // `current_event_id`. Falling back to the unchanged `tm.config()`
        // keeps a bare switch from changing the config at all; the operator's
        // next APPLY, after picking the new source's own event/court/game,
        // sets it properly.
        let new_config = if edited.uses_remote() {
            if selection_owned {
                edited
                    .schedule
                    .as_ref()
                    .and_then(|schedule| schedule.get_game_timing(&edited.game_number))
                    .cloned()
                    .map(|tr| tr.into())
                    .unwrap_or_else(|| tm.config().clone())
            } else {
                tm.config().clone()
            }
        } else {
            edited.config.clone()
        };

        if new_config != *tm.config() {
            if tm.current_period() != GamePeriod::BetweenGames {
                return Some(ConfirmationKind::GameConfigChangedFromApply(new_config));
            }
            // The game the engine held before this APPLY, to tell a hand pick
            // from the refbox's own automatic choice shown back on the page.
            let held_before = tm.next_game_info().as_ref().map(|info| info.number.clone());
            // Safety: precondition checked above (period != BetweenGames / next-game info just set); error path is unreachable in this control flow.
            tm.set_config(new_config.clone()).unwrap();

            let (game, timing) = edited
                .schedule
                .as_ref()
                .map(|schedule| schedule.get_game_and_timing(&edited.game_number))
                .unwrap_or((None, None));
            let start_time = game.map(|g| g.start_time);

            let info = NextGameInfo {
                number: edited.game_number.clone(),
                timing: timing.cloned(),
                start_time,
            };

            if edited.uses_remote() {
                // Held until a timeout on screen ends, like a reviving REFRESH.
                // Safety: the period is BetweenGames (checked above) and the next-game info is passed in; error path is unreachable in this control flow.
                tm.apply_picked_game(info, Instant::now()).unwrap();
            } else {
                tm.set_next_game(info);
                tm.clear_scheduled_game_start();
            }

            std::mem::drop(tm);
            // Snapshot the selection so the immutable borrow on `edited` ends
            // before `commit_link_selection` takes `&mut self`.
            //
            // Guarded on ownership, which `commit_link_selection` deliberately does
            // not do for itself: a selection belonging to the OTHER source must not
            // be committed under this one. `owns` is an id lookup, and custom sites
            // are required to reuse portal event numbering, so the same id resolves
            // in either store — which is why `selection_owned` pairs it with
            // `site_serves`. Committing regardless would put a custom site's event
            // under PORTAL, which is what sent the portal a request for an event
            // only the operator's own server has. The game config and next-game info
            // drawn from that same unowned schedule are guarded separately, by the
            // `new_config` and `game_number` checks above — together, nothing derived
            // from an unowned selection reaches the committed state.
            let link = if selection_owned {
                LinkSelection::from_edited(edited)
            } else {
                LinkSelection {
                    source: edited.source,
                    event_id: None,
                    court: None,
                    schedule: None,
                }
            };

            let picked = edited.game_number.clone();
            self.config.game = new_config;
            self.commit_link_selection(link);
            // After the commit, which clears the hand pick when the event changes.
            if is_hand_pick(&picked, held_before.as_ref()) {
                self.next_game_picked_by_hand = Some(picked);
            }
            return None;
        }

        // The game picked here, if any; recorded once the selection is committed.
        let mut picked = None;

        // Same leak, same fix, as the `new_config` guard above: on a bare
        // remote-to-remote switch the staged game number resolves against the
        // other source's schedule, not the one just committed. Skip this branch
        // entirely rather than build a NextGameInfo out of it.
        if edited.game_number != self.snapshot.game_number
            && (!edited.uses_remote() || selection_owned)
        {
            if tm.current_period() != GamePeriod::BetweenGames {
                return Some(ConfirmationKind::GameNumberChangedFromApply);
            }
            // The game the engine held before this APPLY. Between games the page
            // opens on it, so the guard above holds even when the operator left it
            // alone; only a different game is a hand pick.
            let held_before = tm.next_game_info().as_ref().map(|info| info.number.clone());
            let next_game_info = if edited.uses_remote() {
                let (game, timing) = edited
                    .schedule
                    .as_ref()
                    .map(|schedule| schedule.get_game_and_timing(&edited.game_number))
                    .unwrap_or((None, None));
                NextGameInfo {
                    number: edited.game_number.clone(),
                    timing: timing.cloned(),
                    start_time: game.map(|g| g.start_time),
                }
            } else {
                NextGameInfo {
                    number: edited.game_number.clone(),
                    timing: None,
                    start_time: None,
                }
            };

            if edited.uses_remote() {
                // Held until a timeout on screen ends, like a reviving REFRESH.
                // Safety: the period is BetweenGames (checked above) and the next-game info is passed in; error path is unreachable in this control flow.
                tm.apply_picked_game(next_game_info, Instant::now())
                    .unwrap();
            } else {
                tm.set_next_game(next_game_info);
            }
            if is_hand_pick(&edited.game_number, held_before.as_ref()) {
                picked = Some(edited.game_number.clone());
            }
        }

        std::mem::drop(tm);
        // Snapshot the selection so the immutable borrow on `edited` ends
        // before `commit_link_selection` takes `&mut self`.
        //
        // Guarded on ownership, which `commit_link_selection` deliberately does
        // not do for itself: a selection belonging to the OTHER source must not
        // be committed under this one. `owns` is an id lookup, and custom sites
        // are required to reuse portal event numbering, so the same id resolves
        // in either store — which is why `selection_owned` pairs it with
        // `site_serves`. Committing regardless would put a custom site's event
        // under PORTAL, which is what sent the portal a request for an event
        // only the operator's own server has. The game config and next-game info
        // drawn from that same unowned schedule are guarded separately, by the
        // `new_config` and `game_number` checks above — together, nothing derived
        // from an unowned selection reaches the committed state.
        let link = if selection_owned {
            LinkSelection::from_edited(edited)
        } else {
            LinkSelection {
                source: edited.source,
                event_id: None,
                court: None,
                schedule: None,
            }
        };

        self.commit_link_selection(link);
        // After the commit, which clears the hand pick when the event changes.
        if picked.is_some() {
            self.next_game_picked_by_hand = picked;
        }

        None
    }

    /// Handle the user's selection on a `*FromApply` ConfirmationPage. Mirrors the
    /// logic of `Message::ConfirmationSelected` for the global-Done variants, but
    /// commits only the Game slice and routes back into settings (not out to MainPage).
    fn apply_game_confirmation(&mut self, selection: ConfirmationOption) -> Task<Message> {
        // Dispatch the switch-to-manual confirmation to its own handler so its logic
        // (which does NOT involve a new_config carried in the kind) stays separate from
        // the GameConfigChanged / GameNumberChanged option arms below.
        if matches!(
            self.app_state,
            AppState::ConfirmationPage(ConfirmationKind::SwitchToManualFromApply)
        ) {
            return self.apply_switch_to_manual_confirmation(selection);
        }

        // Re-check at the moment of restart: the break clock can start a game
        // while this confirmation is up, and the restart would lose it. Refused
        // before anything is committed, so App Options still shows the staged edits.
        if selection == ConfirmationOption::RestartAndApply
            && restart_locked_by_game(self.tm.lock().current_period())
        {
            self.app_state =
                AppState::ConfirmationPage(ConfirmationKind::RestartLockedByGame(ConfigPage::App));
            trace!("AppState changed to {:?}", self.app_state);
            return Task::none();
        }

        // Any selection that is not an abandonment commits the Game slice.
        if !matches!(
            selection,
            ConfirmationOption::DiscardChanges | ConfirmationOption::GoBack
        ) {
            self.commit_court_count();
        }

        let new_config = if let AppState::ConfirmationPage(
            ConfirmationKind::GameConfigChangedFromApply(ref config),
        ) = self.app_state
        {
            Some(config.clone())
        } else {
            None
        };

        let mut task = Task::none();
        let app_state = match selection {
            ConfirmationOption::DiscardChanges => {
                // When cancelling a PortalTenantSwitch confirmation the operator was
                // on the App Options sub-page — return them there, not to Main.
                let landing = if matches!(
                    self.app_state,
                    AppState::ConfirmationPage(ConfirmationKind::PortalTenantSwitch { .. })
                ) {
                    ConfigPage::App
                } else {
                    ConfigPage::Main
                };
                task = self.revert_from_snapshot();
                // revert_from_snapshot() consumes the page-entry snapshot, so
                // re-capture one for the landing page. Without this the App
                // Options APPLY button compares against a missing snapshot,
                // reads "nothing changed", and stays greyed for every later
                // edit until the operator leaves and re-enters the page
                // (finding H1). Taken from the edits, as a first entry to the
                // page is; navigate_to_parent takes it from the settings in use.
                // A no-op for the Main landing, where capture_snapshot_for
                // early-returns for navigation-only pages.
                self.capture_snapshot_for(landing);
                AppState::EditGameConfig(landing)
            }
            ConfirmationOption::GoBack => AppState::EditGameConfig(ConfigPage::Game),
            ConfirmationOption::EndGameAndApply => {
                // Safety: *FromApply confirmations are only raised while edited_settings is Some; the invariant is enforced by apply_game_options.
                let edited = self.edited_settings.as_ref().unwrap();
                let link = LinkSelection::from_edited(edited);
                let picked = edited.game_number.clone();
                // Mid-game the game the engine holds is the one in play, which is
                // what the page opened on: keeping it is not a hand pick.
                let hand_pick = is_hand_pick(&picked, Some(&self.snapshot.game_number));
                let mut tm = self.tm.lock();
                let now = Instant::now();
                tm.reset_game(now);
                if let Some(ref config) = new_config {
                    // Safety: precondition checked above (period != BetweenGames / next-game info just set); error path is unreachable in this control flow.
                    tm.set_config(config.clone()).unwrap();
                }

                let (game, timing) = edited
                    .schedule
                    .as_ref()
                    .map(|schedule| schedule.get_game_and_timing(&edited.game_number))
                    .unwrap_or((None, None));
                let start_time = game.map(|g| g.start_time);

                tm.set_next_game(NextGameInfo {
                    number: edited.game_number.clone(),
                    timing: timing.cloned(),
                    start_time,
                });

                if edited.uses_remote() {
                    // Safety: precondition checked above (period != BetweenGames / next-game info just set); error path is unreachable in this control flow.
                    tm.apply_next_game_start(now).unwrap();
                } else {
                    tm.clear_scheduled_game_start();
                }

                std::mem::drop(tm);
                if let Some(config) = new_config {
                    self.config.game = config;
                }
                self.page_entry_snapshot = None;
                // Safety: snapshot generation only fails before the tournament manager is initialised, which happens in RefBoxApp::new().
                let new_snapshot = self.tm.lock().generate_snapshot(now).unwrap();
                // `apply_snapshot` FIRST, before the incoming selections are
                // committed. It processes the OUTGOING game's snapshot — which
                // includes filing that game's result when the clock has just run
                // it out — and it files against whatever event is current at the
                // time. Committing first would file a finished game against the
                // event the operator is switching TO.
                //
                // Both apply arms of THIS handler are ordered this way. The two
                // in `apply_switch_to_manual_confirmation` still commit first,
                // inside `clear_portal_selections_to_manual` — there the commit
                // sets the source to Manual, which makes `handle_game_end` return
                // early, so nothing is filed either way. That is pre-existing and
                // unchanged here; this ordering is not a guarantee extending to
                // them.
                //
                // The stale schedule fetch this can leave behind is harmless, but
                // not because the response is dropped: `RecvSchedule` warns on a
                // mismatch and still caches the payload under the event it was
                // fetched for. It is the live `self.schedule` that is guarded by
                // an event-id check, so the outgoing event's schedule cannot
                // displace the incoming one.
                task = self.apply_snapshot(new_snapshot);
                // Before `persist_config`, which writes the source this sets.
                self.commit_link_selection(link);
                // After the commit, which clears the hand pick when the event changes.
                if hand_pick {
                    self.next_game_picked_by_hand = Some(picked);
                }
                self.persist_config();
                // Paired with `persist_config` exactly as the live Apply path pairs
                // them. The note is what a relaunch restores from, so committing the
                // court in memory without writing it here would leave the next
                // restart re-adopting the old court.
                //
                // AFTER `apply_snapshot`, not before: the note takes its game number
                // from `self.snapshot`, which `apply_snapshot` is what refreshes.
                // Writing first pairs the incoming court with the OUTGOING game — a
                // note naming a game that does not exist on the court beside it.
                self.persist_link_session();
                AppState::EditGameConfig(ConfigPage::Main)
            }
            ConfirmationOption::KeepGameAndApply => {
                // Safety: *FromApply confirmations are only raised while edited_settings is Some; the invariant is enforced by apply_game_options.
                let edited = self.edited_settings.as_ref().unwrap();
                let link = LinkSelection::from_edited(edited);
                let mut tm = self.tm.lock();
                tm.set_game_number(&edited.game_number);
                // Safety: snapshot generation only fails before the tournament manager is initialised, which happens in RefBoxApp::new().
                let new_snapshot = tm.generate_snapshot(Instant::now()).unwrap();
                std::mem::drop(tm);
                self.page_entry_snapshot = None;
                // `apply_snapshot` FIRST, before the incoming selections are
                // committed. It processes the OUTGOING game's snapshot — which
                // includes filing that game's result when the clock has just run
                // it out — and it files against whatever event is current at the
                // time. Committing first would file a finished game against the
                // event the operator is switching TO.
                //
                // Both apply arms of THIS handler are ordered this way. The two
                // in `apply_switch_to_manual_confirmation` still commit first,
                // inside `clear_portal_selections_to_manual` — there the commit
                // sets the source to Manual, which makes `handle_game_end` return
                // early, so nothing is filed either way. That is pre-existing and
                // unchanged here; this ordering is not a guarantee extending to
                // them.
                //
                // The stale schedule fetch this can leave behind is harmless, but
                // not because the response is dropped: `RecvSchedule` warns on a
                // mismatch and still caches the payload under the event it was
                // fetched for. It is the live `self.schedule` that is guarded by
                // an event-id check, so the outgoing event's schedule cannot
                // displace the incoming one.
                task = self.apply_snapshot(new_snapshot);
                // Before `persist_config`, which writes the source this sets.
                self.commit_link_selection(link);
                self.persist_config();
                // Paired with `persist_config` exactly as the live Apply path pairs
                // them. The note is what a relaunch restores from, so committing the
                // court in memory without writing it here would leave the next
                // restart re-adopting the old court.
                //
                // AFTER `apply_snapshot`, not before: the note takes its game number
                // from `self.snapshot`, which `apply_snapshot` is what refreshes.
                // Writing first pairs the incoming court with the OUTGOING game — a
                // note naming a game that does not exist on the court beside it.
                self.persist_link_session();
                AppState::EditGameConfig(ConfigPage::Main)
            }
            ConfirmationOption::RestartAndApply => {
                // Extract the proposed mode and source from the in-flight
                // PortalTenantSwitch state. This arm is only reachable when the
                // app_state is PortalTenantSwitch (the view builder only offers
                // RestartAndApply for that kind).
                let (to_mode, new_source) =
                    if let AppState::ConfirmationPage(ConfirmationKind::PortalTenantSwitch {
                        to_mode,
                        source,
                        ..
                    }) = self.app_state
                    {
                        (to_mode, source)
                    } else {
                        unreachable!("RestartAndApply is only offered by PortalTenantSwitch pages")
                    };

                // Capture the committed source BEFORE anything below overwrites
                // it. The queue flush must be decided on the source the queued
                // items were created under, not the one being applied — see the
                // flush comment below.
                let old_source = self.source;

                // apply_app_options raised this confirmation *before* committing
                // any field, so that Cancel rolls back the whole Apply. That
                // makes this arm the only place the operator's App-page edits can
                // be written, and the restart re-reads config from disk — so
                // anything skipped here is silently lost. The shared helper is
                // what keeps this list from drifting from the live Apply path.
                //
                // Safety: PortalTenantSwitch is only raised by apply_app_options,
                // which returns early unless edited_settings is Some, and the
                // confirmation page offers no action that clears it. Same
                // invariant as the KeepGameAndApply arm above.
                let edited = self.edited_settings.as_ref().unwrap();
                // The "hide_time changed" flag is deliberately dropped: the
                // update server is told at startup, and this process is about to
                // be replaced by a fresh one.
                let _ = commit_app_toggles(&mut self.config, edited);

                // Commit the new mode. The proposed mode was held only in the
                // ConfirmationKind variant and was never written to self.config, so
                // this is the first and only write.
                self.config.mode = to_mode;

                // Commit the source too, mirroring apply_app_options exactly.
                //
                // This is a no-op in every state reachable today: the source can
                // only be changed on the Game page, `edited.source` is seeded
                // from the committed source on entry, and every exit from a page
                // either commits it (the Apply path) or reverts it
                // (CancelConfigPage -> revert_from_snapshot, and the Game
                // snapshot carries `source`). So it always already equals
                // `self.source` here. Kept anyway, because dropping it restores
                // the very asymmetry between the two commit paths that this
                // helper pairing exists to remove — and it becomes a real loss
                // the day a source control appears on the App page.
                //
                // Safe without repointing the live client for the same reason
                // the mode is: this arm always ends in a restart, and the restart
                // rebuilds the client from the committed config. See the repoint
                // invariant in the ApplyConfigPage handler.
                //
                // Read from the confirmation variant rather than from `edited`
                // above, because that is the value the operator was shown and
                // confirmed. The two are equal in any case: the confirmation page
                // offers only Cancel and Restart, so nothing can edit
                // `edited_settings` while it is up.
                self.commit_source(new_source);

                // Clear the current event id. This unpins the portal-health background
                // task from the old tenant's event so it stops probing after restart.
                self.set_current_event_id(None);

                // Flush the portal retry queue. Items queued under the old portal
                // tenant cannot be delivered to the new tenant — discard them so the
                // restarted app starts with a clean queue.
                //
                // Only for the built-in portal, and only for the source the items
                // were queued under, which is why `old_source` is captured above.
                // A custom site is one address the operator typed and it does not
                // change with the mode, so results queued for it are still
                // deliverable to exactly that site after the restart; flushing
                // them would destroy real game results.
                if old_source == GameSource::Portal {
                    if let Err(e) = self.portal_manager.discard_all_queued() {
                        error!("Failed to flush portal queue before restart: {e}");
                        // Continue with restart — the operator pressed Restart and we
                        // must not block. The queue will be treated as stale items for
                        // the new tenant, which the retry logic will eventually discard.
                    }
                }

                // Persist the new mode to disk so the restarted exe reads it.
                if let Err(e) = confy::store(APP_NAME, None, &self.config) {
                    error!("Failed to persist config before restart: {e}");
                    // Continue with restart anyway — the operator pressed Restart.
                }

                // Kill every simulator child so they do not linger as orphans
                // after the iced runtime closes its windows.
                for mut child in self.sim_children.drain(..) {
                    let _ = child.kill();
                }
                // Mark the restart and let iced gracefully close its windows.
                // `main()` will spawn a fresh copy of the exe after the iced
                // runtime returns — this avoids the brief overlap of old and
                // new windows that a synchronous `std::process::exit(0)` would
                // otherwise produce. Mirrored in `Message::LanguageSelectComplete`.
                RESTART_PENDING.store(true, Ordering::Relaxed);
                task = iced::exit();
                AppState::MainPage
            }
            ConfirmationOption::SwitchSource => {
                unreachable!(
                    "SwitchSource is only offered by the SourceSwitchClearsSelection page, \
                     which is dispatched before this function is reached."
                )
            }
            ConfirmationOption::RestartGame => {
                unreachable!(
                    "RestartGame is only offered by the RestartGame page, which is \
                     dispatched before this function is reached."
                )
            }
            ConfirmationOption::SeeQueuedResults | ConfirmationOption::SwitchAnyway => {
                unreachable!(
                    "SeeQueuedResults / SwitchAnyway are only offered by the ResultsWaiting \
                     page, which is dispatched before this function is reached."
                )
            }
        };
        self.app_state = app_state;
        trace!("AppState changed to {:?}", self.app_state);
        task
    }

    /// Handles operator responses to `ConfirmationKind::SwitchToManualFromApply`.
    ///
    /// This confirmation is raised when the operator turns the portal toggle OFF while
    /// a game is in progress.  The four options mean:
    ///
    /// - `EndGameAndApply` — end the current game, reset to a clean manual slate. A
    ///   game number typed before APPLY becomes the next game's.
    /// - `KeepGameAndApply` — leave the running game going; only clear the portal
    ///   next-game/grid so the break after this game uses the nominal break duration
    ///   from the manual config. A game number typed before APPLY renames the running
    ///   game.
    /// - `DiscardChanges` — revert the edited settings and return to the main settings
    ///   page (mirrors the shared DiscardChanges arm).
    /// - `GoBack` — return to the Game sub-page without committing anything (mirrors
    ///   the shared GoBack arm).
    fn apply_switch_to_manual_confirmation(
        &mut self,
        selection: ConfirmationOption,
    ) -> Task<Message> {
        // Any selection that is not an abandonment commits the Game slice.
        if !matches!(
            selection,
            ConfirmationOption::DiscardChanges | ConfirmationOption::GoBack
        ) {
            self.commit_court_count();
        }
        let mut task = Task::none();
        let app_state = match selection {
            ConfirmationOption::EndGameAndApply => {
                // Snapshot the manual config before acquiring the TM lock so the
                // borrow on `edited_settings` is released before the `&mut self`
                // call to `clear_portal_selections_to_manual`.
                //
                // Safety: *FromApply confirmations are only raised while
                // `edited_settings` is Some; the invariant is enforced by
                // `apply_game_options`.
                let edited = self.edited_settings.as_ref().unwrap();
                let manual_config = edited.config.clone();
                let now = Instant::now();
                {
                    let mut tm = self.tm.lock();
                    tm.reset_game(now);
                    // `set_config` must run BEFORE `reset_to_manual_break` because
                    // `reset_to_manual_break` reads `self.config.nominal_break` to
                    // set the break clock.  After `reset_game` the period is
                    // `BetweenGames`, so `set_config` cannot error.
                    tm.set_config(manual_config.clone()).unwrap();
                    // Overrides reset_game's minimum-break clock with the nominal
                    // break; also resets the game number to "0", clears the
                    // next-game / grid, drops the schedule link, and starts the
                    // break counting down. `clear_portal_selections_to_manual`
                    // below commits the same manual source to the app, so the
                    // engine's view of linkage and the app's end up agreeing.
                    tm.reset_to_manual_break(now);
                    use_manual_number(&mut tm, &edited.game_number);
                }
                self.clear_portal_selections_to_manual(manual_config);
                self.stage_live_game_number();
                // Clear the page-entry snapshot like the sibling apply arms so a
                // later path can't read a stale "has changes" state.
                self.page_entry_snapshot = None;
                // Safety: snapshot generation only fails before the tournament
                // manager is initialised, which happens in `RefBoxApp::new()`.
                let new_snapshot = self.tm.lock().generate_snapshot(now).unwrap();
                task = self.apply_snapshot(new_snapshot);
                AppState::EditGameConfig(ConfigPage::Main)
            }
            ConfirmationOption::KeepGameAndApply => {
                // The game keeps running.  Do NOT call set_config or
                // reset_to_manual_break — that would error (game in progress) or
                // disrupt the live clock.  Only clear the portal next-game/grid so
                // the break after this game uses the nominal break duration from the
                // manual config, and use the game number if one was typed.
                //
                // Safety: *FromApply confirmations are only raised while
                // `edited_settings` is Some; the invariant is enforced by
                // `apply_game_options`.
                let edited = self.edited_settings.as_ref().unwrap();
                let manual_config = edited.config.clone();
                {
                    let mut tm = self.tm.lock();
                    tm.clear_portal_next_game();
                    use_manual_number(&mut tm, &edited.game_number);
                }
                self.clear_portal_selections_to_manual(manual_config);
                self.stage_live_game_number();
                // Clear the page-entry snapshot like the sibling apply arms so a
                // later path can't read a stale "has changes" state.
                self.page_entry_snapshot = None;
                // Safety: snapshot generation only fails before the tournament
                // manager is initialised, which happens in `RefBoxApp::new()`.
                let new_snapshot = self.tm.lock().generate_snapshot(Instant::now()).unwrap();
                task = self.apply_snapshot(new_snapshot);
                AppState::EditGameConfig(ConfigPage::Main)
            }
            ConfirmationOption::DiscardChanges => {
                task = self.revert_from_snapshot();
                AppState::EditGameConfig(ConfigPage::Main)
            }
            ConfirmationOption::GoBack => AppState::EditGameConfig(ConfigPage::Game),
            ConfirmationOption::RestartAndApply => {
                unreachable!("RestartAndApply is only offered by PortalTenantSwitch pages")
            }
            ConfirmationOption::SwitchSource => {
                unreachable!(
                    "SwitchSource is only offered by the SourceSwitchClearsSelection page, \
                     which is dispatched before this function is reached."
                )
            }
            ConfirmationOption::RestartGame => {
                unreachable!(
                    "RestartGame is only offered by the RestartGame page, which is \
                     dispatched before this function is reached."
                )
            }
            ConfirmationOption::SeeQueuedResults | ConfirmationOption::SwitchAnyway => {
                unreachable!(
                    "SeeQueuedResults / SwitchAnyway are only offered by the ResultsWaiting \
                     page, which is dispatched before this function is reached."
                )
            }
        };
        self.app_state = app_state;
        trace!("AppState changed to {:?}", self.app_state);
        task
    }

    fn capture_snapshot_for(&mut self, page: ConfigPage) {
        let Some(edited) = self.edited_settings.as_ref() else {
            return;
        };
        let Some(snapshot) = page_snapshot(page, edited) else {
            return;
        };
        self.page_entry_snapshot = Some(snapshot);
    }

    /// Like `capture_snapshot_for`, but taken from the settings in use instead of the
    /// edits. Locks `self.tm`, so never call it while a `tm` guard is held.
    fn capture_live_snapshot_for(&mut self, page: ConfigPage) {
        let live = self.live_editable_settings(TokenStatus::Checking);
        let Some(edited) = self.edited_settings.as_ref() else {
            return;
        };
        if let Some(snapshot) = snapshot_in_use(page, live, edited) {
            self.page_entry_snapshot = Some(snapshot);
        }
    }

    fn revert_from_snapshot(&mut self) -> Task<Message> {
        let (Some(edited), Some(snapshot)) = (
            self.edited_settings.as_mut(),
            self.page_entry_snapshot.take(),
        ) else {
            return Task::none();
        };
        let event_left = edited.current_event_id.clone();
        snapshot.revert_into(edited);
        if edited.current_event_id == event_left {
            Task::none()
        } else {
            // The row still shows what was learned about the event just left.
            self.refresh_shown_token()
        }
    }

    fn persist_config(&self) {
        if let Err(e) = confy::store(APP_NAME, None, &self.config) {
            error!("Failed to persist config: {e}");
        }
    }

    /// The settings as they are live (applied) right now, in the editor's
    /// shape. Locks `self.tm` for the game config, so never call it while a
    /// `tm` guard is held.
    fn live_editable_settings(&self, token_status: TokenStatus) -> EditableSettings {
        EditableSettings {
            config: self.tm.lock().config().clone(),
            game_number: if self.snapshot.current_period == GamePeriod::BetweenGames {
                self.snapshot.next_game_number.clone()
            } else {
                self.snapshot.game_number.clone()
            },
            white_on_right: self.config.hardware.white_on_right,
            brightness: self.config.hardware.brightness,
            front_display_layout: self.config.front_display_layout,
            source: self.source,
            remembered_remote: self.config.remembered_remote,
            custom_site: self.config.custom_site.clone(),
            token_status,
            current_event_id: self.current_event_id.clone(),
            current_court: self.current_court.clone(),
            schedule: self.schedule.clone(),
            sound: self.config.sound.clone(),
            mode: self.config.mode,
            hide_time: self.config.hide_time,
            courts: self.config.courts_in_use(),
            collect_scorer_cap_num: self.config.collect_scorer_cap_num,
            track_fouls_and_warnings: self.config.track_fouls_and_warnings,
            force_keypad_numbers: self.config.force_keypad_numbers,
            show_behind_schedule_time: self.config.show_behind_schedule_time,
            confirm_score: self.config.confirm_score,
            audible_countdown: self.config.audible_countdown,
            live_updates: self.config.live_updates,
            pending_language: None,
            original_language: None,
            beep_test_levels: None,
            selected_level: 0,
        }
    }

    /// Initialize `edited_settings` from the current app/TM state and
    /// navigate to the Game Options editor, landing on `landing`.
    ///
    /// Used by both `Message::EditGameConfig` (landing = `ConfigPage::Main`)
    /// and `Message::EditGameConfigPage` (arbitrary landing page, e.g. for
    /// the game-info table tap-through added in Task 7).
    fn enter_game_config(&mut self, landing: ConfigPage) -> Task<Message> {
        let mut task = Task::none();

        // Whether a key is on file for the event this editor is about to show, asked of the
        // store. Reading the shared client instead made the row report an event the refbox holds
        // a good key for as disconnected, because that client's key had been cleared by an
        // earlier visit to the picker.
        let token_status = if self.uwhportal_client.is_some() {
            match self.current_event_id.clone() {
                Some(event_id)
                    if key_for_event(
                        &self.config,
                        self.current_site.base_url.expose(),
                        &event_id,
                    )
                    .is_some() =>
                {
                    task = self.check_uwhportal_auth(&event_id);
                    TokenStatus::Checking
                }
                _ => TokenStatus::Rejected,
            }
        } else {
            TokenStatus::Rejected
        };

        let edited_settings = self.live_editable_settings(token_status);

        self.edited_settings = Some(edited_settings);

        self.app_state = AppState::EditGameConfig(landing);
        // Start change-watching for the landing page right away. Without this,
        // entering the editor directly on a real page (e.g. the game-info
        // shortcut into Game Options) leaves no page-entry snapshot, so
        // page_has_changes always reports "no changes" and Apply never enables.
        // No-op for Main/User landings (capture_snapshot_for early-returns).
        self.capture_snapshot_for(landing);
        trace!("AppState changed to {:?}", self.app_state);
        if landing == ConfigPage::Game {
            task = Task::batch(vec![task, self.look_for_event_list()]);
        }
        task
    }

    /// Leave Settings for the main page, dropping the edits not applied. Then act on a
    /// schedule that arrived while Settings was open, which gives the next game its
    /// start time and timing.
    fn close_settings(&mut self) -> Task<Message> {
        self.edited_settings = None;
        self.app_state = AppState::MainPage;
        trace!("AppState changed to {:?}", self.app_state);

        let period = self.tm.lock().current_period();
        if !schedule_waits_on_settings(
            std::mem::take(&mut self.schedule_arrived_in_settings),
            self.schedule.is_some(),
            period,
        ) {
            return Task::none();
        }
        let (Some(event_id), Some(schedule)) =
            (self.current_event_id.clone(), self.schedule.clone())
        else {
            return Task::none();
        };
        info!(
            "Settings closed; acting on the schedule for event {} that arrived while it was open",
            event_id.full()
        );
        // The replay must not hide the tap that closed Settings from the
        // repeated-message guard.
        let closing_message = self.last_message.clone();
        let task = self.handle_message(Message::RecvSchedule(
            event_id,
            schedule,
            self.site_generation,
        ));
        self.last_message = closing_message;
        task
    }

    fn navigate_to_parent(&mut self, page: ConfigPage) {
        let parent = match page {
            ConfigPage::Game | ConfigPage::App | ConfigPage::User | ConfigPage::Language => {
                ConfigPage::Main
            }
            ConfigPage::Display | ConfigPage::Sound => ConfigPage::User,
            ConfigPage::Remotes(_, _) => ConfigPage::Sound,
            ConfigPage::Buzzer => ConfigPage::Sound,
            ConfigPage::CustomSite(_) => ConfigPage::Game,
            ConfigPage::Main => ConfigPage::Main,
        };
        self.app_state = AppState::EditGameConfig(parent);
        // Re-capture the parent's snapshot so its Apply gate works after returning
        // from a sub-page (Cancel/Apply on a sub-page consumes or clears the snapshot).
        // It comes from the settings in use, so an edit not yet applied stays pending
        // and CANCEL restores the value in use.
        // Main and User own no fields, so nothing is stored for those parents (the
        // `tm` lock is still taken).
        self.capture_live_snapshot_for(parent);
    }
}

impl Drop for RefBoxApp {
    fn drop(&mut self) {
        for mut child in self.sim_children.drain(..) {
            info!("Waiting for sim child");
            // Best-effort: a wait() failure here (e.g. the child was
            // already reaped) must not panic inside Drop, which would
            // mask the real shutdown reason.
            let _ = child.wait();
        }
    }
}

impl RefBoxApp {
    /// Whether the game-info power button and the power page are shown: only on
    /// the Pi, or when forced on for testing.
    fn power_controls_visible(&self) -> bool {
        self.is_pi || self.force_power_controls
    }

    pub(super) fn new(flags: RefBoxAppFlags) -> (Self, Task<Message>) {
        let RefBoxAppFlags {
            config,
            config_dir,
            serial_ports,
            binary_port,
            json_port,
            sim_children,
            sim_spawn_config,
            require_https,
            fullscreen,
            list_all_events,
            force_power_controls,
            install_path,
            restart_argv,
            show_rolled_back,
        } = flags;

        // Paint in the saved display mode from the first frame.
        crate::app::theme::set_display_mode(config.display_mode);

        // The clock is deliberately NOT started here. Whether there is anything to
        // count down to depends on the startup source and the restored link note,
        // neither of which has been read yet, and a break started now cannot be
        // taken back: it would count fifteen minutes down toward a game that is
        // never coming. Started (or parked) once, below, after both are known.
        let mut tm = TournamentManager::new(config.game.clone());
        tm.set_game_number_step(config.courts_in_use() as u32);

        // In BeepTest mode, also build a cadence engine. `None` for the
        // ordinary Hockey/Rugby modes — the game `tm` above remains the
        // single source of truth there.
        let beep_test_tm = if config.mode == Mode::BeepTest {
            Some(BeepTestManager::new(config.beep_test.clone()))
        } else {
            None
        };

        // A custom site is the one source that comes back on its own after a
        // relaunch: the event it uses is written inside the saved URL, so there
        // is nothing to restore from the portal link note. Portal mode is still
        // decided by that note further down, exactly as before.
        let startup_source = if config.source == GameSource::Custom {
            // Asked of the parser directly rather than through `site_target`: that function builds
            // a Custom target from this very call and returns `None` for no other reason, so the
            // two cannot disagree -- and only the parser hands back *why* it refused.
            match custom_site::parse_custom_site(&config.custom_site.url) {
                Ok(_) => GameSource::Custom,
                Err(reason) => {
                    error!(
                        "{}",
                        unusable_saved_address_log_line(reason, "starting with manual games")
                    );
                    GameSource::Manual
                }
            }
        } else {
            GameSource::Manual
        };

        // Falls back to the built-in portal for Manual and Portal alike: the
        // client always exists, and which games the operator gets is decided by
        // `source`, not by which site the idle client happens to hold.
        let current_site = site_target(
            startup_source,
            config.mode,
            &config.custom_site,
            require_https,
        )
        .unwrap_or_else(|| portal_target(config.mode, require_https));

        #[cfg(debug_assertions)]
        let scramble_token_pending = std::env::var("UWH_PORTAL_SCRAMBLE_TOKEN").is_ok();
        #[cfg(debug_assertions)]
        if scramble_token_pending {
            warn!(
                "UWH_PORTAL_SCRAMBLE_TOKEN armed: in-memory token will be invalidated after first event link"
            );
        }
        let uwhportal_client = build_site_client(&current_site).map(|c| Arc::new(Mutex::new(c)));

        // Shared event id the background portal task consults for its
        // periodic `verify_token` check. Mirrors `current_event_id` on
        // `RefBoxApp`; both start `None` here and are kept in sync via
        // `set_current_event_id` on every subsequent write.
        let portal_event_id: SelectedEventId = Arc::new(Mutex::new(None));
        let portal_access_keys: SharedAccessKeys = Arc::new(Mutex::new(Default::default()));
        // One discard counter, shared by the portal manager and its uploader, so discarding the
        // retry queue also refuses any post the background task already holds.
        let portal_discard_epoch: DiscardEpoch = Default::default();

        // The live sender runs until `live_frames` is dropped with the app, so its handle is not
        // kept. The same goes for the stats sender and `stats_frames`.
        let (live_frames, live_frames_rx) = watch::channel(None);
        let _ = spawn_live_sender_if_client(
            uwhportal_client.as_ref(),
            &portal_access_keys,
            live_frames_rx,
        );
        let (stats_frames, stats_frames_rx) = watch::channel(None);
        let _ = spawn_stats_sender_if_client(
            uwhportal_client.as_ref(),
            &portal_access_keys,
            stats_frames_rx,
        );

        let tm = SharedGame::new(tm);

        let has_led_panel = !serial_ports.is_empty();

        let update_sender = UpdateSender::new(
            serial_ports,
            binary_port,
            json_port,
            config.hide_time,
            config.mode == Mode::BeepTest,
            if has_led_panel || config.mode == Mode::BeepTest {
                crate::sim_frame::FrontDisplayLayout::Default
            } else {
                config.front_display_layout
            },
        );

        let sound =
            SoundController::new(config.sound.clone(), update_sender.get_trigger_flash_fn());

        let snapshot = Default::default();

        // If the queue file exists but is unreadable (rare — permission
        // error on the refbox's own config dir), we log and fall back to
        // a fresh in-memory queue under the system temp dir so the UI can
        // still start. If even the temp dir refuses I/O (e.g. a locked-
        // down loaner laptop), we fall back to a degraded mode with no
        // persistence and the portal indicator pinned Red so the operator
        // sees the problem — but the core game clock and scoring still
        // work, which is what matters at the pool.
        //
        // The production `UwhPortalIo` is built from a clone of the shared
        // `UwhPortalClient` handle so that token mutations on the UI thread are
        // immediately visible to the background retry task. If the client
        // failed to construct (only possible on a bad https-only config), we go
        // straight to degraded mode (a visible red indicator, no background
        // task) rather than a `NullIo` uploader — a `NullIo`-backed manager
        // would report success for every call, keeping the dot green while it
        // fake-resolved (deleted) every queued game and nothing reached the
        // portal (finding M6).
        std::fs::create_dir_all(&config_dir).ok();

        let (portal_manager, portal_event_rx) = match &uwhportal_client {
            // No portal client: degraded mode (red, not-sending). See above.
            None => {
                warn!(
                    "portal client unavailable; portal subsystem starting in degraded \
                     (red, not-sending) mode — no results will be uploaded this session"
                );
                PortalManager::new_degraded(&config_dir)
            }
            // Have a client: build the real uploader, trying `config_dir` first,
            // then `std::env::temp_dir()`, then falling back to degraded mode if
            // even the temp dir refuses I/O. Each attempt gets its own freshly
            // built `UwhPortalIo`, so the retry helper is a closure.
            Some(client) => {
                let try_new_manager = |dir: &std::path::Path| {
                    PortalManager::new(
                        dir,
                        UwhPortalIo::new(
                            Arc::clone(client),
                            Arc::clone(&portal_event_id),
                            Arc::clone(&portal_access_keys),
                            Arc::clone(&portal_discard_epoch),
                        ),
                        Arc::clone(&portal_discard_epoch),
                    )
                };
                match try_new_manager(&config_dir) {
                    Ok(pair) => pair,
                    Err(primary_err) => {
                        error!(
                            "portal manager startup failed on config dir ({}); falling back to temp dir",
                            primary_err
                        );
                        match try_new_manager(&std::env::temp_dir()) {
                            Ok(pair) => pair,
                            Err(secondary_err) => {
                                error!(
                                    "portal manager also failed on temp dir ({}); \
                                     continuing in degraded mode — retry queue will not persist, \
                                     portal indicator will show red",
                                    secondary_err
                                );
                                PortalManager::new_degraded(&config_dir)
                            }
                        }
                    }
                }
            }
        };
        let portal_event_rx = Arc::new(Mutex::new(Some(portal_event_rx)));

        let default_app_state = home_page(config.mode);

        // After a startup auto-revert, land on the Updates page showing the
        // one-time rollback notice instead of the normal landing screen. The
        // backup was consumed (renamed away) by the revert, so no revert button
        // is offered. `last_app_state` stays the normal default so Back is sane.
        let initial_app_state = if show_rolled_back {
            AppState::Updates {
                state: UpdateUiState::RolledBack,
                backup_available: false,
            }
        } else {
            default_app_state.clone()
        };

        let mut new = Self {
            pen_edit: ListEditor::new(tm.clone()),
            warn_edit: ListEditor::new(tm.clone()),
            foul_edit: ListEditor::new(tm.clone()),
            entry_opened_with: None,
            tm,
            beep_test_tm,
            beep_test_snapshot: BeepTestSnapshot::default(),
            config,
            edited_settings: Default::default(),
            page_entry_snapshot: None,
            snapshot,
            app_state: initial_app_state,
            last_app_state: default_app_state,
            time_edit_old: (Duration::ZERO, None),
            held_schedule: None,
            last_message: Message::NoAction,
            last_goal_tap: BlackWhiteBundle::default(),
            update_sender,
            uwhportal_client,
            portal_event_id,
            portal_access_keys,
            live_frames,
            stats_frames,
            current_site,
            site_generation: 0,
            require_https,
            source: startup_source,
            events: EventStore::default(),
            event_list_retry: RetryClock::default(),
            event_fetch_retries: EventFetchRetries::default(),
            token_recheck: RetryClock::default(),
            token_check: 0,
            schedule: None,
            game_rosters: BlackWhiteBundle {
                black: Vec::new(),
                white: Vec::new(),
            },
            team_rosters: BTreeMap::new(),
            current_event_id: None,
            current_court: None,
            schedule_arrived_in_settings: false,
            pending_restore_game: None,
            next_game_picked_by_hand: None,
            pending_restore_schedule: None,
            last_played: None,
            last_played_start: None,
            sound,
            sim_children,
            sim_spawn_config,
            has_led_panel,
            beep_test_has_run: false,
            beep_test_display_layout: crate::sim_frame::FrontDisplayLayout::Default,
            list_all_events,
            is_pi: crate::app::power_control::detect_raspberry_pi(),
            force_power_controls,
            mouse_alarm_held: false,
            spacebar_held: false,
            delay_showing: false,
            alarm_delay_token: 0,
            timeout_revive: None,
            timeout_revive_token: 0,
            portal_manager,
            portal_detail_return: None,
            portal_event_rx,
            config_dir,
            install_path,
            restart_argv,
            pending_update: None,
            update_backup_version: None,
            #[cfg(debug_assertions)]
            scramble_token_pending,
        };

        // Before anything else touches it: the background uploader resolves a key per call from
        // this, and nothing else publishes until the operator switches source or logs in again.
        // Left unpublished, a restart left every queued result undeliverable while the foreground
        // read the same keys from `config` and reported the login healthy.
        new.publish_access_keys();

        // Restore a recent portal link so a relaunch (language change, self-update)
        // or a short shutdown comes back recognized instead of dormant. A stale or
        // cross-portal note is simply not restored (the app starts dormant) but the
        // note is NOT deleted here: a Raspberry Pi can boot with an uncorrected clock,
        // and deleting on a momentarily-wrong clock would permanently lose a recent
        // link and force the operator to re-supply the token on every restart. The
        // note's real lifecycle lives in `persist_link_session` (rewritten on Apply /
        // heartbeat, deleted when the portal is switched off or no event is linked).
        // See ADR 011/017 amendment and
        // docs/superpowers/specs/2026-06-25-portal-link-restore-resilience-design.md.
        //
        // A note is restored only into the site it was written against — see
        // `decide_restore`. That replaces a blanket skip for custom sites, which was
        // there because a note carrying only an event id could not say whose event it
        // was, so applying one would have moved the operator off their own site.
        let current_site = new.note_site();
        match crate::portal_manager::link_session::load_or_none(&new.config_dir) {
            Ok(Some(note)) => {
                if decide_restore(
                    &note,
                    time::OffsetDateTime::now_utc(),
                    new.config.mode,
                    &current_site,
                ) {
                    info!(
                        "Restoring {:?} link to {} (court {:?}, game {:?})",
                        note.site,
                        note.event_id.full(),
                        note.court,
                        note.current_game
                    );
                    // The note matched this refbox's configured site, so this commits
                    // the source it was written against rather than forcing Portal.
                    new.source = match note.site {
                        NoteSite::Portal => GameSource::Portal,
                        NoteSite::Custom { .. } => GameSource::Custom,
                    };
                    new.current_court = note.court.clone();
                    new.pending_restore_game = note.current_game.clone();
                    // Push the remembered game into the engine now rather than
                    // waiting for a schedule. With the network off no schedule ever
                    // arrives, and an engine with nothing next used to answer
                    // `game_number + 1` — the phantom that played a game unattended
                    // and queued a 0-0. Timing and start time stay unknown until a
                    // schedule confirms them.
                    if let Some(ref number) = note.current_game {
                        new.tm.lock().set_next_game(NextGameInfo {
                            number: number.clone(),
                            timing: None,
                            start_time: None,
                        });
                    }
                    new.last_played = note.last_played.clone();
                    new.last_played_start = note.last_played_start;
                    new.set_current_event_id(Some(note.event_id.clone()));
                    // Defer the schedule fetch to RecvEventList (after the event
                    // list populates self.events) so it can't race ahead of the
                    // event list and silently skip the game re-selection.
                    //
                    // Portal only: a custom site has no event list, so RecvEventList
                    // never arrives and this would wait forever. `adopt_custom_event`
                    // — pushed into the startup tasks below — fetches that site's
                    // schedule itself, and sees this restored event as unchanged (the
                    // address it parses is the one the note was matched on), so it
                    // leaves the restored court and anchor standing.
                    if matches!(note.site, NoteSite::Portal) {
                        new.pending_restore_schedule = Some(note.event_id);
                    }
                } else {
                    info!(
                        "Link note present but stale, cross-portal or for another \
                         site; starting dormant (note kept)"
                    );
                }
            }
            Ok(None) => {}
            Err(e) => error!("Failed to read portal_link.json: {e}"),
        }

        // Every decision that can settle the startup source has now been made: the
        // saved custom site above, and the portal-link note just restored. Tell the
        // engine once, from the app's own answer, so no startup path can miss it —
        // neither of those two routes through `commit_source`, and an engine left
        // unlinked while games come from a site goes on naming them by arithmetic,
        // which is the invented game this whole change exists to remove. Manual
        // leaves the flag false: manual mode numbers its games sequentially.
        //
        // The break clock is started here, not at construction, because only now is
        // it known whether a game is coming. Nothing next means nothing to count
        // down to, so the clock is parked at 0:00 — the same state a court played to
        // the end of its schedule is left in, so a restart comes back to the state it
        // left rather than to a fifteen-minute countdown toward nothing.
        let linked = new.uses_remote();
        {
            let mut tm = new.tm.lock();
            tm.set_schedule_linked(linked);
            if tm.next_game_number().is_empty() {
                // why this cannot panic: `TournamentManager::new` leaves the clock
                // `Stopped` and nothing above starts it, and `set_game_clock_time`
                // only errors while the clock is running.
                tm.set_game_clock_time(Duration::ZERO).unwrap();
            } else {
                tm.start_clock(Instant::now());
            }
        }

        // The event-list fetch pushed below no longer waits for the operator to
        // turn Using-UWH-Portal ON — that dormancy was relaxed 2026-08-27; see
        // the comment at the fetch itself for why.
        let mut startup_tasks = vec![if fullscreen {
            window::get_latest().and_then(|w| window::change_mode(w, window::Mode::Fullscreen))
        } else {
            Task::none()
        }];
        // The portal's event list is fetched whatever the source, so that
        // choosing UWH PORTAL in the editor finds the list already there rather
        // than an empty picker — and, critically, never the custom site's own
        // event standing in for it. Offline this fails and is logged; see
        // `request_event_list`. This relaxes ADR 017's dormancy contract for
        // the event list alone; see the 2026-08-27 amendment.
        startup_tasks.push(new.request_event_list());
        // A custom site's event is named in its URL rather than picked from a
        // list, so it is adopted directly. This is also what brings its
        // schedule and teams back after a restart.
        if new.source == GameSource::Custom {
            startup_tasks.push(new.adopt_custom_event());
        }
        // Arm a one-shot ~20s timer. If the app is still running when it fires,
        // startup was healthy and the update trial marker can be cleared so a
        // later boot is not mistaken for a failed update trial.
        startup_tasks.push(Task::future(async {
            tokio::time::sleep(std::time::Duration::from_secs(20)).await;
            Message::UpdaterHealthyCheck
        }));
        let task = Task::batch(startup_tasks);

        (new, task)
    }

    fn manual_alarm_hold_duration(&self) -> Duration {
        match (self.snapshot.current_period, self.snapshot.timeout) {
            (
                GamePeriod::FirstHalf
                | GamePeriod::SecondHalf
                | GamePeriod::OvertimeFirstHalf
                | GamePeriod::OvertimeSecondHalf
                | GamePeriod::SuddenDeath,
                None,
            ) => Duration::from_millis(150),
            _ => Duration::from_secs(1),
        }
    }

    /// Handle one message, then bring the live-update frame up to date. The refresh runs after
    /// EVERY message rather than at a list of call sites: no tick runs while the game clock is
    /// stopped, so a score, timeout, time edit or settings apply made then must refresh the frame
    /// itself, and a list of call sites would miss the next one added.
    pub(super) fn update(&mut self, message: Message) -> Task<Message> {
        // Take the screen tag off a tap first, before anything below looks at the
        // message: TIME EDIT's APPLY and CANCEL are only recognised untagged. A tap
        // drawn on a screen that has since gone is dropped here.
        let tap = match &message {
            Message::Tap {
                screen,
                message: inner,
            } => {
                // The screen kind only: the message itself can be a digit of the Portal
                // login code or part of a typed URL. `handle_message` traces it in full.
                debug!("Tap from {screen:?}");
                Some((*screen, inner.clone()))
            }
            _ => None,
        };
        let now = screen_kind(&self.app_state);
        let Some(message) = untag(message, now) else {
            if let Some((screen, inner)) = tap {
                warn!("Ignoring {inner:?}: drawn on {screen:?}, now on {now:?}");
            }
            return Task::none();
        };
        let time_edit_was_running = match self.app_state {
            AppState::TimeEdit(was_running, ..) => Some(was_running),
            _ => None,
        };
        let closed_by_apply_or_cancel = matches!(message, Message::TimeEditComplete { .. });
        let mut task = self.handle_message(message);
        // Any route off the TIME EDIT page other than APPLY or CANCEL acts like CANCEL:
        // resume the clock if it was running when the page opened. Handled here, once,
        // for every message, rather than in each route that can close the page. Before
        // the held-reply replay below, so the reply is acted on under a running clock,
        // the order `finish_time_edit_with_held_schedule` uses.
        if let Some(was_running) = time_edit_was_running {
            if !matches!(self.app_state, AppState::TimeEdit(..)) {
                let mut tm = self.tm.lock();
                if side_exit_resumes_clock(
                    was_running,
                    closed_by_apply_or_cancel,
                    tm.clock_is_running(),
                    tm.in_score_confirm_pause(),
                ) {
                    info!("TIME EDIT left without APPLY or CANCEL; resuming the clock");
                    let now = Instant::now();
                    tm.start_clock(now);
                    if let Err(e) = tm.update(now) {
                        error!("Could not update the clock on leaving TIME EDIT: {e}");
                    }
                    let snapshot = tm.generate_snapshot(now);
                    drop(tm);
                    match snapshot {
                        Some(snapshot) => {
                            let resumed = self.apply_snapshot(snapshot);
                            task = Task::batch([task, resumed]);
                        }
                        None => error!("Could not generate a snapshot on leaving TIME EDIT"),
                    }
                }
            }
        }
        // A schedule reply held while TIME EDIT was open must never be stranded. APPLY
        // and CANCEL act on it themselves (`finish_time_edit_with_held_schedule`), but
        // other messages can also take the operator off the page (the health tile, a
        // timeout ended on the page that ends the game, a score confirmation queued
        // before the page opened). Whatever closed it, act on the reply now.
        if self.held_schedule.is_some() && !matches!(self.app_state, AppState::TimeEdit(..)) {
            if let Some((event_id, schedule, issued_at)) = self.held_schedule.take() {
                info!(
                    "TIME EDIT closed without APPLY or CANCEL; acting on the schedule for \
                     event {} held while it was open",
                    event_id.full()
                );
                // The replay must not hide the message that closed the page from the
                // repeated-message guard, or a double-tap of it would run twice.
                let closing_message = self.last_message.clone();
                let replay =
                    self.handle_message(Message::RecvSchedule(event_id, schedule, issued_at));
                self.last_message = closing_message;
                task = Task::batch([task, replay]);
            }
        }
        self.refresh_live_frame();
        task
    }

    /// Publish the live-update frame and the in-play stats frame for the game as the engine has
    /// it now: one engine read per call (see [`live_engine_read`]), falling back to the snapshot
    /// the last handler applied. On that fallback the stats frame is left as it was.
    fn refresh_live_frame(&mut self) {
        // Off (or not possible here): nothing to publish, so skip the lock and the allocation that
        // every message would otherwise pay for.
        if !effective_live_updates(self.config.live_updates, self.config.mode, self.source) {
            publish_live_frame(&self.live_frames, None);
            publish_stats_frame(&self.stats_frames, None);
            return;
        }
        let site = published_site(&self.current_site);
        // One lock, one read: `self.snapshot` can lag the engine (a message that changes the
        // engine without applying a snapshot), so pairing it with a live clock flag could send a
        // frame no game was ever in.
        let read = live_engine_read(&mut self.tm.lock(), Instant::now());
        let (snapshot, details) = read.snapshot_and_details(&self.snapshot);
        let inputs = live_inputs(
            &self.config,
            self.source,
            &site,
            self.current_event_id.as_ref(),
            snapshot,
            read.game_clock_running,
            details,
        );
        let frame = live_frame_for_site(self.current_site.kind, &inputs);
        publish_live_frame(&self.live_frames, frame);
        refresh_stats_frame(
            &self.stats_frames,
            self.current_site.kind,
            &inputs,
            read.fresh_stats(),
        );
    }

    fn handle_message(&mut self, message: Message) -> Task<Message> {
        trace!("Handling message: {message:?}");

        if !message.is_repeatable() && (message == self.last_message) {
            warn!("Ignoring a repeated message: {message:?}");
            self.last_message = message.clone();
            return Task::none();
        } else {
            self.last_message = message.clone();
        }

        let in_zero_gap = tap_lands_in_the_zero_gap(&message, &self.tm.lock(), Instant::now());
        if in_zero_gap {
            warn!(
                "Ignoring {message:?}: the clock has passed 0:00 and the game has not moved on yet"
            );
            return Task::none();
        }

        match message {
            Message::NewSnapshot(update) => {
                let task = self.apply_tick(update.snapshot, update.caught_up);
                // Here rather than inside `apply_tick`, so a stale tick's early
                // return still refreshes it. Other callers of `apply_tick` rely on
                // the once-a-second `PortalUiTick` refresh, so they lag by at most
                // a second.
                self.refresh_delay_state();
                task
            }
            Message::EditTime => {
                let now = Instant::now();
                let mut tm = self.tm.lock();
                let was_running = tm.clock_is_running();
                tm.stop_clock(now).unwrap();
                let game_time = tm.game_clock_time(now).unwrap();
                let timeout_time = tm.timeout_clock_time(now);
                self.time_edit_old = (game_time, timeout_time);
                self.last_app_state = self.app_state.clone();
                self.app_state = AppState::TimeEdit(was_running, game_time, timeout_time);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::ChangeTime {
                increase,
                secs,
                timeout,
            } => {
                // Read at each tap: the timeout ribbon works on this page, so a timeout
                // can start, end or change kind while it is open. The guard is dropped
                // before the match.
                let team_limit = {
                    let tm = self.tm.lock();
                    team_timeout_edit_limit(
                        timeout,
                        tm.in_team_timeout(),
                        tm.config().team_timeout_duration,
                    )
                };
                let (dur, large_max, cap_secs) = match self.app_state {
                    AppState::TimeEdit(_, ref mut game_dur, ref mut timeout_dur) => {
                        match time_edit_target(game_dur, timeout_dur, timeout) {
                            Some((dur, large_max)) => (dur, large_max, team_limit),
                            None => {
                                warn!(
                                    "Ignoring the timeout +/- on TIME EDIT: the timeout has already ended"
                                );
                                return Task::none();
                            }
                        }
                    }
                    AppState::ParameterEditor(_, ref mut dur, _) => (dur, false, None),
                    AppState::SuddenDeathEditor(ref mut edit) => (&mut edit.length, false, None),
                    AppState::KeypadPage(KeypadPage::TeamTimeouts(ref mut dur, _), _) => {
                        (dur, false, None)
                    }
                    _ => unreachable!(),
                };
                let max = Duration::from_secs(if large_max {
                    MAX_LONG_STRINGABLE_SECS as u64
                } else {
                    MAX_STRINGABLE_SECS as u64
                });
                let old = *dur;
                let new = changed_time(old, increase, secs, max, cap_secs);
                let uncapped = changed_time(old, increase, secs, max, None);
                *dur = new;
                if let Some(limit) = cap_secs.filter(|_| new != uncapped) {
                    info!(
                        "TIME EDIT: held a team timeout at {} s (configured length {limit} s)",
                        new.as_secs()
                    );
                }
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::TimeEditComplete { canceled } => {
                if let AppState::TimeEdit(was_running, game_time, timeout_time) = self.app_state {
                    if let Some(held) = self.held_schedule.take() {
                        return self.finish_time_edit_with_held_schedule(
                            canceled,
                            was_running,
                            (game_time, timeout_time),
                            held,
                        );
                    }
                    // No engine error on this path is unwrapped: each is logged and the
                    // rest carries on, as `finish_time_edit_with_held_schedule` does.
                    let mut tm = self.tm.lock();
                    let now = Instant::now();
                    if !canceled {
                        if let Err(e) = tm.set_game_clock_time(game_time) {
                            error!("Could not set the game clock from TIME EDIT: {e}");
                        }
                        if let Some(time) = timeout_time {
                            if let Err(e) = tm.set_timeout_clock_time(time) {
                                error!("Could not set the timeout clock from TIME EDIT: {e}");
                            }
                        }
                    }
                    if was_running {
                        tm.start_clock(now);
                        if let Err(e) = tm.update(now) {
                            error!("Could not update the clock on closing TIME EDIT: {e}");
                        }
                    }
                    let snapshot = tm.generate_snapshot(now);
                    drop(tm);
                    let task = match snapshot {
                        Some(snapshot) => self.apply_snapshot(snapshot),
                        None => {
                            error!("Could not generate a snapshot on closing TIME EDIT");
                            Task::none()
                        }
                    };
                    self.app_state = self.last_app_state.clone();
                    trace!("AppState changed to {:?}", self.app_state);
                    task
                } else {
                    // APPLY and CANCEL in one frame, or a repeat with a tick between them,
                    // can both be delivered before the screen redraws: the page is closed
                    // already, so there is nothing left to do.
                    warn!(
                        "TIME EDIT closed already; ignoring a late {}",
                        if canceled { "CANCEL" } else { "APPLY" }
                    );
                    Task::none()
                }
            }
            Message::StartPlayNow => {
                let mut tm = self.tm.lock();
                let now = Instant::now();
                let left_period = tm.current_period();
                if let Err(e) = tm.start_play_now(now) {
                    // Reachable errors: a court whose schedule is finished (START NOW is
                    // greyed out anyway), a timeout running, or a tap that arrives just
                    // after the break ran out on its own and play already began. Log and
                    // do nothing -- in particular, no buzzer -- rather than crash the
                    // refbox mid-tournament.
                    warn!("Could not start play now: {e}");
                    return Task::none();
                }
                let snapshot = tm.generate_snapshot(now).unwrap();
                std::mem::drop(tm);
                // Buzz only after the engine accepted the tap. A tap while the break
                // already shows 0:00 (under a second left) can still land here after
                // `maybe_play_sound` buzzed; the sound worker drops a second AutoBuzzer
                // while the first is still queued, so it is not heard twice.
                if start_now_plays_buzzer(left_period, self.config.sound.auto_sound_start_play) {
                    info!("START NOW: triggering buzzer");
                    self.sound.trigger_buzzer();
                }
                self.apply_snapshot(snapshot)
            }
            Message::EditScores => {
                let tm = self.tm.lock();
                self.app_state = AppState::ScoreEdit {
                    scores: tm.get_scores(),
                };
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::AddNewScore(color) => {
                let task = if self.config.collect_scorer_cap_num {
                    // Opens with `team_score` off: naming the scorer is the
                    // normal case, so the grid stays live and the operator taps
                    // TEAM SCORE only when there is no individual to credit.
                    self.app_state = AppState::KeypadPage(
                        KeypadPage::AddScore {
                            color: Some(color),
                            team_score: false,
                            confirming: false,
                        },
                        0,
                    );
                    Task::none()
                } else {
                    let now = Instant::now();
                    if goal_tap_is_a_repeat(&mut self.last_goal_tap, color, now) {
                        warn!(
                            "Ignoring a second GOAL tap for {color:?} within \
                             {GOAL_REPEAT_WINDOW:?} of the last one"
                        );
                        return Task::none();
                    }
                    let mut tm = self.tm.lock();
                    let next_state = if tm.current_period() == GamePeriod::SuddenDeath {
                        // Safe: add_deciding_goal's only Err comes from pause_for_confirm, which
                        // cannot fail in sudden death — it accepts a stopped clock and clears any
                        // active timeout. The period check above guarantees we are in it.
                        tm.add_deciding_goal(color, 0, now).unwrap();
                        AppState::ConfirmScores
                    } else {
                        tm.add_score(color, 0, now);
                        AppState::MainPage
                    };
                    let snapshot = tm.generate_snapshot(now).unwrap(); // TODO: Remove this unwrap
                    std::mem::drop(tm);
                    let task = self.apply_snapshot(snapshot);
                    self.app_state = next_state;
                    task
                };
                trace!("AppState changed to {:?}", self.app_state);
                task
            }
            Message::AddGoalInConfirm => {
                // Opens with nothing selected: the page cannot know who scored, so the
                // operator taps the team, then the scorer or TEAM SCORE.
                self.app_state = AppState::KeypadPage(
                    KeypadPage::AddScore {
                        color: None,
                        team_score: false,
                        confirming: true,
                    },
                    0,
                );
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::ChangeScore { color, increase } => match self.app_state {
                AppState::ScoreEdit { ref mut scores } => {
                    if increase {
                        scores[color] = scores[color].saturating_add(1);
                    } else {
                        scores[color] = scores[color].saturating_sub(1);
                    }
                    trace!("AppState changed to {:?}", self.app_state);
                    Task::none()
                }
                AppState::ConfirmScores => {
                    let mut tm = self.tm.lock();
                    let now = Instant::now();
                    if !tm.change_score_in_confirm(color, increase, now) {
                        warn!("The score was confirmed before this change, so it was not made");
                        return Task::none();
                    }
                    let snapshot = tm.generate_snapshot(now);
                    std::mem::drop(tm);
                    match snapshot {
                        Some(snapshot) => self.apply_snapshot(snapshot),
                        None => {
                            error!("Could not generate a snapshot after a score change");
                            Task::none()
                        }
                    }
                }
                _ => unreachable!(),
            },
            Message::ScoreEditComplete { canceled } => {
                let mut tasks = vec![];
                let mut tm = self.tm.lock();
                let now = Instant::now();

                self.app_state = if let AppState::ScoreEdit { scores } = self.app_state {
                    if !canceled {
                        if tm.current_period() == GamePeriod::SuddenDeath
                            && (scores.black != scores.white)
                        {
                            // Safe: see Message::AddNewScore — pause_for_confirm cannot fail in
                            // sudden death, and the period check above guarantees we are in it.
                            tm.set_deciding_scores(scores, now).unwrap();
                            AppState::ConfirmScores
                        } else {
                            tm.set_scores(scores, now);
                            AppState::MainPage
                        }
                    } else {
                        AppState::MainPage
                    }
                } else {
                    unreachable!()
                };

                let snapshot = tm.generate_snapshot(now).unwrap(); // `now` is in the past!
                std::mem::drop(tm);
                tasks.push(self.apply_snapshot(snapshot));

                trace!("AppState changed to {:?}", self.app_state);
                Task::batch(tasks)
            }
            Message::PenaltyOverview => {
                if let Err(e) = self.pen_edit.start_session() {
                    warn!("Failed to start penalty edit session: {e}");
                    self.pen_edit.abort_session();
                    self.pen_edit.start_session().unwrap();
                }
                self.app_state = AppState::PenaltyOverview(BlackWhiteBundle { black: 0, white: 0 });
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::WarningOverview => {
                if let Err(e) = self.warn_edit.start_session() {
                    warn!("Failed to start warning edit session: {e}");
                    self.warn_edit.abort_session();
                    self.warn_edit.start_session().unwrap();
                }
                self.app_state = AppState::WarningOverview(BlackWhiteBundle { black: 0, white: 0 });
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::FoulOverview => {
                if let Err(e) = self.foul_edit.start_session() {
                    warn!("Failed to start foul edit session: {e}");
                    self.foul_edit.abort_session();
                    self.foul_edit.start_session().unwrap();
                }
                self.app_state = AppState::FoulOverview(OptColorBundle {
                    black: 0,
                    equal: 0,
                    white: 0,
                });
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::Scroll { which, up } => {
                apply_scroll(&mut self.app_state, which, up);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::PenaltyOverviewComplete { canceled } => {
                if canceled {
                    self.pen_edit.abort_session();
                    self.app_state = AppState::MainPage;
                } else if let Err(e) = self.pen_edit.apply_changes(Instant::now()) {
                    let err_string = format!(
                        "An error occurred while applying the changes to the penalties. \
                        Some of the changes may have been applied. Please retry any remaining changes.\n\n\
                        Error Message:\n{e}"
                    );
                    error!("{err_string}");
                    self.pen_edit.abort_session();
                    self.app_state =
                        AppState::ConfirmationPage(ConfirmationKind::Error(err_string));
                } else {
                    self.app_state = AppState::MainPage;
                }
                let snapshot = self.tm.lock().generate_snapshot(Instant::now()).unwrap();
                let task = self.apply_snapshot(snapshot);
                trace!("AppState changed to {:?}", self.app_state);
                task
            }
            Message::WarningOverviewComplete { canceled } => {
                if canceled {
                    self.warn_edit.abort_session();
                    self.app_state = AppState::WarningsSummaryPage {
                        foul_line: 0,
                        warning_line: 0,
                    };
                } else if let Err(e) = self.warn_edit.apply_changes(Instant::now()) {
                    let err_string = format!(
                        "An error occurred while applying the changes to the warnings. \
                    Some of the changes may have been applied. Please retry any remaining changes.\n\n\
                    Error Message:\n{e}"
                    );
                    error!("{err_string}");
                    self.warn_edit.abort_session();
                    self.app_state =
                        AppState::ConfirmationPage(ConfirmationKind::Error(err_string));
                } else {
                    self.app_state = AppState::WarningsSummaryPage {
                        foul_line: 0,
                        warning_line: 0,
                    };
                }
                let snapshot = self.tm.lock().generate_snapshot(Instant::now()).unwrap();
                let task = self.apply_snapshot(snapshot);
                trace!("AppState changed to {:?}", self.app_state);
                task
            }
            Message::FoulOverviewComplete { canceled } => {
                if canceled {
                    self.foul_edit.abort_session();
                    self.app_state = AppState::WarningsSummaryPage {
                        foul_line: 0,
                        warning_line: 0,
                    };
                } else if let Err(e) = self.foul_edit.apply_changes(Instant::now()) {
                    let err_string = format!(
                        "An error occurred while applying the changes to the fouls. \
                    Some of the changes may have been applied. Please retry any remaining changes.\n\n\
                    Error Message:\n{e}"
                    );
                    error!("{err_string}");
                    self.foul_edit.abort_session();
                    self.app_state =
                        AppState::ConfirmationPage(ConfirmationKind::Error(err_string));
                } else {
                    self.app_state = AppState::WarningsSummaryPage {
                        foul_line: 0,
                        warning_line: 0,
                    };
                }
                let snapshot = self.tm.lock().generate_snapshot(Instant::now()).unwrap();
                let task = self.apply_snapshot(snapshot);
                trace!("AppState changed to {:?}", self.app_state);
                task
            }
            Message::ChangeKind(new_kind) => {
                if let AppState::KeypadPage(KeypadPage::Penalty(_, _, ref mut kind, _), _) =
                    self.app_state
                {
                    *kind = new_kind;
                } else {
                    unreachable!()
                }
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::ChangeInfraction(new_infraction) => {
                match self.app_state {
                    AppState::KeypadPage(KeypadPage::Penalty(_, _, _, ref mut infraction), _)
                    | AppState::KeypadPage(
                        KeypadPage::FoulAdd {
                            ref mut infraction, ..
                        },
                        _,
                    )
                    | AppState::KeypadPage(
                        KeypadPage::WarningAdd {
                            ref mut infraction, ..
                        },
                        _,
                    ) => {
                        *infraction = new_infraction;
                    }
                    _ => unreachable!(),
                }
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::PenaltyEditComplete { canceled, deleted } => {
                if !canceled {
                    if let AppState::KeypadPage(
                        KeypadPage::Penalty(origin, color, kind, infraction),
                        player_num,
                    ) = self.app_state
                    {
                        if deleted {
                            if let Some((old_color, index)) = origin {
                                self.pen_edit.delete_item(old_color, index).unwrap();
                            } else {
                                unreachable!();
                            }
                        } else {
                            let player_num = player_num.try_into().unwrap();
                            if let Some((old_color, index)) = origin {
                                self.pen_edit
                                    .edit_item(
                                        old_color, index, color, player_num, kind, infraction,
                                    )
                                    .unwrap();
                            } else {
                                self.pen_edit
                                    .add_item(color, player_num, kind, infraction)
                                    .unwrap();
                            }
                        }
                    } else {
                        unreachable!();
                    }
                }
                self.app_state = AppState::PenaltyOverview(BlackWhiteBundle { black: 0, white: 0 });
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::WarningEditComplete {
                canceled,
                deleted,
                ret_to_overview,
            } => {
                if !canceled {
                    if let AppState::KeypadPage(
                        KeypadPage::WarningAdd {
                            origin,
                            color,
                            infraction,
                            team_warning,
                            ..
                        },
                        player_num,
                    ) = self.app_state
                    {
                        let player_num = if team_warning {
                            None
                        } else {
                            Some(player_num.try_into().unwrap())
                        };

                        if deleted {
                            if let Some((old_color, index)) = origin {
                                self.warn_edit.delete_item(old_color, index).unwrap();
                            } else {
                                unreachable!();
                            }
                        } else if !ret_to_overview {
                            self.tm
                                .lock()
                                .add_warning(color, player_num, infraction, Instant::now())
                                .unwrap();
                        } else if let Some((old_color, index)) = origin {
                            self.warn_edit
                                .edit_item(old_color, index, color, player_num, (), infraction)
                                .unwrap();
                        } else {
                            self.warn_edit
                                .add_item(color, player_num, (), infraction)
                                .unwrap();
                        }
                    } else {
                        unreachable!();
                    }
                }
                self.app_state = if !ret_to_overview {
                    AppState::MainPage
                } else {
                    AppState::WarningOverview(BlackWhiteBundle { black: 0, white: 0 })
                };
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::FoulEditComplete {
                canceled,
                deleted,
                ret_to_overview,
            } => {
                if !canceled {
                    if let AppState::KeypadPage(
                        KeypadPage::FoulAdd {
                            origin,
                            color,
                            infraction,
                            ..
                        },
                        player_num,
                    ) = self.app_state
                    {
                        let player_num = foul_player_number(color, player_num);

                        if deleted {
                            if let Some((old_color, index)) = origin {
                                self.foul_edit.delete_item(old_color, index).unwrap();
                            } else {
                                unreachable!();
                            }
                        } else if !ret_to_overview {
                            self.tm
                                .lock()
                                .add_foul(color, player_num, infraction, Instant::now())
                                .unwrap();
                        } else if let Some((old_color, index)) = origin {
                            self.foul_edit
                                .edit_item(old_color, index, color, player_num, (), infraction)
                                .unwrap();
                        } else {
                            self.foul_edit
                                .add_item(color, player_num, (), infraction)
                                .unwrap();
                        }
                    } else {
                        unreachable!();
                    }
                }
                self.app_state = if !ret_to_overview {
                    AppState::MainPage
                } else {
                    AppState::FoulOverview(OptColorBundle {
                        black: 0,
                        equal: 0,
                        white: 0,
                    })
                };
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::KeypadPage(mut page) => {
                self.entry_opened_with = None;
                let init_val = match page {
                    KeypadPage::AddScore { .. }
                    | KeypadPage::Penalty(None, _, _, _)
                    | KeypadPage::FoulAdd { origin: None, .. }
                    | KeypadPage::WarningAdd { origin: None, .. } => 0,
                    KeypadPage::Penalty(Some((color, index)), _, _, _) => {
                        self.pen_edit.get_item(color, index).unwrap().player_number as u32
                    }
                    KeypadPage::WarningAdd {
                        origin: Some((color, index)),
                        ..
                    } => self
                        .warn_edit
                        .get_item(color, index)
                        .unwrap()
                        .player_number
                        .map(|n| n.into())
                        .unwrap_or(0),
                    KeypadPage::FoulAdd {
                        origin: Some((color, index)),
                        ..
                    } => self
                        .foul_edit
                        .get_item(color, index)
                        .unwrap()
                        .player_number
                        .map(|n| n.into())
                        .unwrap_or(0),
                    KeypadPage::TeamTimeouts(_, _) => self
                        .edited_settings
                        .as_ref()
                        .map(|s| s.config.num_team_timeouts_allowed as u32)
                        .unwrap_or(self.config.game.num_team_timeouts_allowed as u32),
                    KeypadPage::GameNumber(_) => self
                        .edited_settings
                        .as_ref()
                        .unwrap()
                        .game_number
                        .parse()
                        .unwrap_or(0),
                    KeypadPage::PortalLogin(ref mut id, _) => {
                        // Linking is refused while a game is in progress. A
                        // successful link immediately re-requests the schedule,
                        // which would replace the loaded schedule under a
                        // running game — and the operator has no reason to be
                        // linking then. Same rule as the site-change guard:
                        // a game in progress, not merely a running clock,
                        // because the between-games clock always runs.
                        if self.tm.lock().current_period() != GamePeriod::BetweenGames {
                            self.app_state =
                                AppState::ConfirmationPage(ConfirmationKind::LinkLockedByGame);
                            trace!("AppState changed to {:?}", self.app_state);
                            return Task::none();
                        }
                        // why this cannot panic: this branch only runs when the
                        // portal client was successfully constructed at startup,
                        // and the guard is held only for a synchronous `id()` call.
                        *id = self.uwhportal_client.as_ref().unwrap().lock().unwrap().id();
                        0
                    }
                };
                if let KeypadPage::WarningAdd {
                    origin,
                    ref mut team_warning,
                    ..
                } = page
                {
                    *team_warning = initial_team_warning(
                        *team_warning,
                        origin.is_none(),
                        self.config.collect_scorer_cap_num,
                    );
                }
                // `None` for a page that does not hold an existing entry.
                let is_deleted = match page {
                    KeypadPage::Penalty(Some((color, index)), _, _, _) => {
                        self.pen_edit.is_deleted(color, index).ok()
                    }
                    KeypadPage::WarningAdd {
                        origin: Some((color, index)),
                        ..
                    } => self.warn_edit.is_deleted(color, index).ok(),
                    KeypadPage::FoulAdd {
                        origin: Some((color, index)),
                        ..
                    } => self.foul_edit.is_deleted(color, index).ok(),
                    _ => None,
                };
                self.entry_opened_with = entry_to_compare(page, init_val, is_deleted);
                self.app_state = AppState::KeypadPage(page, init_val);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::KeypadButtonPress(key) => {
                if let AppState::KeypadPage(ref page, ref mut val) = self.app_state {
                    let new_val = match key {
                        KeypadButton::Zero => val.saturating_mul(10),
                        KeypadButton::One => val.saturating_mul(10).saturating_add(1),
                        KeypadButton::Two => val.saturating_mul(10).saturating_add(2),
                        KeypadButton::Three => val.saturating_mul(10).saturating_add(3),
                        KeypadButton::Four => val.saturating_mul(10).saturating_add(4),
                        KeypadButton::Five => val.saturating_mul(10).saturating_add(5),
                        KeypadButton::Six => val.saturating_mul(10).saturating_add(6),
                        KeypadButton::Seven => val.saturating_mul(10).saturating_add(7),
                        KeypadButton::Eight => val.saturating_mul(10).saturating_add(8),
                        KeypadButton::Nine => val.saturating_mul(10).saturating_add(9),
                        KeypadButton::Delete => val.saturating_div(10),
                    };
                    if new_val <= page.max_val() {
                        *val = new_val;
                    }
                } else {
                    unreachable!()
                }
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::SelectPlayerNumber(number) => {
                if let AppState::KeypadPage(ref page, ref mut val) = self.app_state {
                    if number <= page.max_val() {
                        *val = number;
                    }
                } else {
                    unreachable!()
                }
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::SetCourtCount(courts) => {
                if let AppState::KeypadPage(KeypadPage::GameNumber(ref mut staged), _) =
                    self.app_state
                {
                    *staged = courts;
                } else {
                    unreachable!()
                }
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::SetTeamTimeoutCount(count) => {
                if let AppState::KeypadPage(KeypadPage::TeamTimeouts(_, _), ref mut val) =
                    self.app_state
                {
                    *val = count;
                } else {
                    unreachable!()
                }
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::SetTeamTimeoutLength(new_len) => {
                if let AppState::KeypadPage(KeypadPage::TeamTimeouts(ref mut dur, _), _) =
                    self.app_state
                {
                    *dur = new_len;
                } else {
                    unreachable!()
                }
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::ChangeColor(new_color) => {
                let (old_color, old_num) = match self.app_state {
                    AppState::KeypadPage(
                        KeypadPage::Penalty(_, color, _, _) | KeypadPage::WarningAdd { color, .. },
                        player_num,
                    ) => (Some(color), player_num),
                    AppState::KeypadPage(
                        KeypadPage::AddScore { color, .. } | KeypadPage::FoulAdd { color, .. },
                        player_num,
                    ) => (color, player_num),
                    _ => {
                        unreachable!()
                    }
                };
                // Decided before the colour changes: it depends on what the panel
                // was showing for the old team.
                let new_num = match new_color {
                    Some(new_color) => {
                        let rosters = self.picker_rosters();
                        let old_team: &[u8] = match old_color {
                            Some(old_color) => &rosters[old_color],
                            None => &[],
                        };
                        number_after_team_tap(
                            old_num,
                            old_team,
                            &rosters[new_color],
                            self.config.mode,
                            self.config.keypad_numbers_forced(),
                        )
                    }
                    // An equal foul names no player.
                    None => 0,
                };
                match self.app_state {
                    AppState::KeypadPage(
                        KeypadPage::AddScore { ref mut color, .. },
                        ref mut player_num,
                    ) => {
                        // Only the foul page sends no colour; a goal is always a team's.
                        *color = Some(new_color.expect("Invalid color value"));
                        *player_num = new_num;
                    }
                    AppState::KeypadPage(
                        KeypadPage::Penalty(_, ref mut color, _, _),
                        ref mut player_num,
                    )
                    | AppState::KeypadPage(
                        KeypadPage::WarningAdd { ref mut color, .. },
                        ref mut player_num,
                    ) => {
                        *color = new_color.expect("Invalid color value");
                        *player_num = new_num;
                    }
                    AppState::KeypadPage(
                        KeypadPage::FoulAdd { ref mut color, .. },
                        ref mut player_num,
                    ) => {
                        *color = new_color;
                        *player_num = new_num;
                    }
                    _ => {
                        unreachable!()
                    }
                }
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::AddScoreComplete { canceled } => {
                let mut task = Task::none();
                self.app_state = if !canceled {
                    if let AppState::KeypadPage(
                        KeypadPage::AddScore {
                            color, confirming, ..
                        },
                        player,
                    ) = self.app_state
                    {
                        // Defense in depth: the view greys APPLY until a team is tapped.
                        let Some(color) = color else {
                            warn!("Ignoring a goal with no team chosen");
                            return Task::none();
                        };
                        // Safe: the keypad caps its value at `max_val()` = 99, so it always
                        // fits a u8.
                        let player = player.try_into().unwrap();
                        let mut tm = self.tm.lock();
                        let now = Instant::now();

                        let kind = goal_kind(confirming, tm.current_period());
                        let added = match kind {
                            GoalKind::InConfirm => tm.add_goal_in_confirm(color, player, now),
                            GoalKind::DecidesSuddenDeath => {
                                // Safe: add_deciding_goal's only Err comes from
                                // pause_for_confirm, which cannot fail in sudden death (it
                                // accepts a stopped clock and clears any active timeout), and
                                // `goal_kind` guarantees we are in it.
                                tm.add_deciding_goal(color, player, now).unwrap();
                                true
                            }
                            GoalKind::InPlay => {
                                tm.add_score(color, player, now);
                                true
                            }
                        };
                        let app_state = page_after_add_goal(
                            confirming,
                            kind == GoalKind::DecidesSuddenDeath,
                            tm.in_score_confirm_pause(),
                        );

                        if added {
                            let snapshot = tm.generate_snapshot(now).unwrap();
                            std::mem::drop(tm);
                            task = self.apply_snapshot(snapshot);
                        } else {
                            warn!(
                                "The score was confirmed before this {color} goal by \
                                 #{player} was applied, so it was not added"
                            );
                        }

                        app_state
                    } else {
                        unreachable!()
                    }
                } else {
                    let confirming = matches!(
                        self.app_state,
                        AppState::KeypadPage(
                            KeypadPage::AddScore {
                                confirming: true,
                                ..
                            },
                            _
                        )
                    );
                    let window_open = self.tm.lock().in_score_confirm_pause();
                    page_after_add_goal(confirming, false, window_open)
                };
                trace!("AppState changed to {:?}", self.app_state);
                task
            }
            Message::ShowGameDetails => {
                self.app_state = AppState::GameDetailsPage(false);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::ClosePowerPage => {
                self.app_state = power_page_close_target(self.edited_settings.is_some());
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::OpenPowerPage => {
                // Mid-game the Power page is refused (PO 2026-12-07): it only shuts
                // down or restarts, and either one loses the game.
                if restart_locked_by_game(self.tm.lock().current_period()) {
                    self.app_state = AppState::ConfirmationPage(
                        ConfirmationKind::RestartLockedByGame(ConfigPage::Main),
                    );
                    trace!("AppState changed to {:?}", self.app_state);
                    return Task::none();
                }
                self.app_state = AppState::PowerPage;
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::PowerAction(action) => {
                // Re-check at the moment of the tap: the break clock can start a game
                // while the operator is on this page.
                if restart_locked_by_game(self.tm.lock().current_period()) {
                    self.app_state = AppState::ConfirmationPage(
                        ConfirmationKind::RestartLockedByGame(ConfigPage::Main),
                    );
                    trace!("AppState changed to {:?}", self.app_state);
                    return Task::none();
                }
                match action {
                    PowerAction::RestartRefbox => {
                        // Reuse the existing graceful-restart path: kill sim children,
                        // mark the restart, and let iced close its windows; `main()`
                        // respawns the exe (see RESTART_PENDING).
                        for mut child in self.sim_children.drain(..) {
                            let _ = child.kill();
                        }
                        RESTART_PENDING.store(true, Ordering::Relaxed);
                        iced::exit()
                    }
                    // The real OS commands run only on an actual Pi; off-Pi (forced
                    // on for testing) they log so a walkthrough can't power off the
                    // test machine.
                    PowerAction::ShutDownPi => {
                        if self.is_pi {
                            if let Err(e) = power_control::shut_down_pi() {
                                error!("Failed to power off the Pi: {e}");
                            }
                        } else {
                            info!(
                                "--force-power-controls: would power off the Pi (systemctl poweroff)"
                            );
                        }
                        Task::none()
                    }
                    PowerAction::RestartPi => {
                        if self.is_pi {
                            if let Err(e) = power_control::reboot_pi() {
                                error!("Failed to reboot the Pi: {e}");
                            }
                        } else {
                            info!("--force-power-controls: would reboot the Pi (systemctl reboot)");
                        }
                        Task::none()
                    }
                }
            }
            Message::UpdateAudioOutput => {
                self.sound.reload_audio_output();
                Task::none()
            }
            Message::OpenNewDisplay => {
                if self.has_led_panel {
                    // Defense in depth — the UI grays the button out when an
                    // LED panel is connected, so this branch should be
                    // unreachable via normal interaction. Log if it ever fires.
                    warn!(
                        "Ignoring OpenNewDisplay: a serial LED panel is connected; \
                         simulator windows are disabled in this configuration"
                    );
                    return Task::none();
                }
                match crate::spawn_sim_child(&self.sim_spawn_config) {
                    Ok(child) => {
                        info!(
                            "Opened new sim window; total now {}",
                            self.sim_children.len() + 1
                        );
                        self.sim_children.push(child);
                    }
                    Err(e) => {
                        error!("Failed to spawn new sim window: {e:?}");
                    }
                }
                Task::none()
            }
            Message::OpenPortalDetailPage => {
                // Opened from the tile. Closing returns to the main page, with
                // the exceptions `portal_detail_return_on_open` lists.
                self.portal_detail_return =
                    portal_detail_return_on_open(&self.app_state, self.portal_detail_return);
                self.app_state = AppState::PortalDetailPage { scroll_index: 0 };
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::ClosePortalDetailPage => {
                let confirm_open = self.tm.lock().in_score_confirm_pause();
                match portal_detail_close_target(self.portal_detail_return.take(), confirm_open) {
                    // The tile may have been tapped from inside Settings, which this leaves.
                    AppState::MainPage => self.close_settings(),
                    target => {
                        self.app_state = target;
                        trace!("AppState changed to {:?}", self.app_state);
                        Task::none()
                    }
                }
            }
            Message::ClosePortalAttentionAction => {
                self.app_state = AppState::PortalDetailPage { scroll_index: 0 };
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::PortalEvent(ev) => {
                // The background portal task woke us with a state-change
                // signal. Most variants are notifications whose effect on
                // indicator state is already covered by `ui_tick`'s
                // recompute — the main-thread `PortalManager` is the
                // source of truth. `ItemResolved` is the one variant
                // where the main-thread queue needs a mutation: we
                // remove the item and record it in the recent-success
                // ring so it appears on the detail page.
                match ev {
                    PortalEvent::ItemResolved(id) => {
                        self.portal_manager.on_item_resolved(id);
                    }
                    PortalEvent::ScoreSentStatsPending(id) => {
                        self.portal_manager.on_score_sent_stats_pending(id);
                    }
                    PortalEvent::StatsMayHaveLanded(id) => {
                        self.portal_manager.on_stats_may_have_landed(id);
                    }
                    PortalEvent::ItemAttempted { id, attempts, at } => {
                        self.portal_manager.on_item_attempted(id, attempts, at);
                    }
                    PortalEvent::HealthChanged | PortalEvent::ItemUpdated => {
                        self.portal_manager.ui_tick();
                    }
                    PortalEvent::TokenStatus(valid) => {
                        self.portal_manager.on_token_status(valid);
                    }
                    PortalEvent::TokenUnreachable => {
                        self.portal_manager.on_token_unreachable();
                    }
                }
                // The background task fires verify_token on its cadence
                // (~5 min when healthy). Use that heartbeat to refresh the link
                // note's last-active timestamp (and current game number) so the
                // 48h restore window tracks real usage, not just first link.
                if self.uses_remote() && self.current_event_id.is_some() {
                    self.persist_link_session();
                }
                Task::none()
            }
            Message::PortalUiTick => {
                // Pure UI-layer tick that lets the 30-minute stuck-item
                // escalation reach the screen without waiting for an
                // unrelated re-render.
                self.portal_manager.ui_tick();
                // Fires once a second whatever the clock is doing, so the DELAY
                // indicator's show/hide memory keeps up while the clock is stopped.
                self.refresh_delay_state();

                // Ask again for what a site that could not be reached never sent.
                let now = Instant::now();
                let mut tasks = vec![];
                // Beep Test has no use for the list, on any source.
                if self.config.mode != Mode::BeepTest
                    && event_list_retry_due(
                        self.event_list_retry,
                        self.source,
                        self.edited_settings.as_ref().map(|edited| edited.source),
                        self.events.awaiting_list(GameSource::Portal),
                        now,
                    )
                {
                    // The EVENT row keeps saying "No Connection" until the answer arrives.
                    let no_connection = self.events.no_connection();
                    tasks.push(self.request_event_list());
                    if no_connection {
                        self.events.portal_unreachable();
                    }
                }
                let source = self.reply_source();
                if site_serves(self.current_site.kind, source) {
                    let linked = self.current_event_id.as_ref().map(|event| InUse {
                        event,
                        has_schedule: self.schedule.is_some(),
                    });
                    let staged = self.edited_settings.as_ref().and_then(|edited| {
                        Some(InUse {
                            event: edited.current_event_id.as_ref()?,
                            has_schedule: edited.schedule.is_some(),
                        })
                    });
                    let due = self.event_fetch_retries.take_due(now, |event, fetch| {
                        still_wanted(&self.events, source, &[linked, staged], event, fetch)
                    });
                    for (event_id, fetch) in due {
                        tasks.push(match fetch {
                            EventFetch::Schedule => self.request_schedule(event_id),
                            EventFetch::Teams => self.request_teams_list(event_id),
                        });
                    }
                }
                let game_page_open =
                    matches!(self.app_state, AppState::EditGameConfig(ConfigPage::Game));
                // The row keeps saying "No Connection" until the answer arrives.
                let recheck = self
                    .edited_settings
                    .as_ref()
                    .filter(|edited| {
                        token_recheck_due(
                            self.token_recheck,
                            edited.token_status,
                            game_page_open,
                            now,
                        )
                    })
                    .and_then(|edited| edited.current_event_id.clone());
                if let Some(event_id) = recheck {
                    tasks.push(self.check_uwhportal_auth(&event_id));
                }
                Task::batch(tasks)
            }
            Message::PortalRowTapped(id) => {
                if self.portal_manager.has_startup_problem() {
                    // The portal subsystem never started, so no row here is
                    // actionable and every route out of a tap is misleading:
                    // there is no background task to retry with (a retry would
                    // silently reset the timer and look like it worked), and
                    // Discard would permanently delete — unarchived — results
                    // the operator was never given a chance to send. Consistent
                    // with the rest of this state: the startup-failure row is
                    // not tappable and REFRESH declines to spin.
                    return Task::none();
                }
                // Stuck and stats-pending rows both open the Retry / Discard
                // page, so a stats item can be discarded as well as retried.
                match portal_row_tap_outcome(
                    self.portal_manager.is_stuck(&id),
                    self.portal_manager.is_stats_pending(&id),
                ) {
                    PortalRowTapOutcome::OpenAttention => {
                        self.app_state = AppState::PortalAttentionAction {
                            item_id: id,
                            discard_armed: false,
                        };
                        trace!("AppState changed to {:?}", self.app_state);
                    }
                    PortalRowTapOutcome::RetryNow => {
                        // Young score-pending row tapped — force an immediate retry.
                        if let Err(e) = self.portal_manager.force_immediate_retry(&id) {
                            error!("force_immediate_retry failed: {e}");
                        }
                    }
                }
                Task::none()
            }
            Message::PortalForceSubmit(id) => {
                match attention_retry(self.portal_manager.is_stats_pending(&id)) {
                    // Stats-pending: one stats attempt. The score was
                    // already accepted, so it must not be resent with force.
                    AttentionRetry::StatsOnly => self.portal_manager.request_stats_retry(&id),
                    AttentionRetry::ForceScore => {
                        if let Err(e) = self.portal_manager.force_submit(&id) {
                            error!("force_submit failed: {e}");
                        }
                    }
                }
                self.app_state = AppState::PortalDetailPage { scroll_index: 0 };
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::PortalRetryAll => {
                if let Err(e) = self.portal_manager.retry_all() {
                    error!("retry_all failed: {e}");
                }
                Task::none()
            }
            Message::PortalDiscardTapped(id) => {
                // Snapshot the current attention-page state before any
                // mutation so we don't fight the borrow checker when
                // reassigning `self.app_state` below.
                let current = if let AppState::PortalAttentionAction {
                    item_id,
                    discard_armed,
                } = &self.app_state
                {
                    Some((item_id.clone(), *discard_armed))
                } else {
                    None
                };
                if let Some((item_id, discard_armed)) = current {
                    if item_id == id {
                        if discard_armed {
                            if let Err(e) = self.portal_manager.discard(&id) {
                                error!("discard failed: {e}");
                            }
                            self.app_state = AppState::PortalDetailPage { scroll_index: 0 };
                        } else {
                            self.app_state = AppState::PortalAttentionAction {
                                item_id: id,
                                discard_armed: true,
                            };
                        }
                        trace!("AppState changed to {:?}", self.app_state);
                    }
                }
                Task::none()
            }
            Message::RequestGameRestart => {
                // Only raises the confirmation page. Whether a restart is still
                // possible is decided when the operator confirms, not here: the
                // clock keeps running while the page is up.
                self.app_state = AppState::ConfirmationPage(ConfirmationKind::RestartGame);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::RequestPortalRefresh => {
                // Only spin the REFRESH button when there is actually an event
                // to refresh AND a site the refbox could reach; otherwise
                // nothing would arrive to clear the flag. The no-client case is
                // real: a degraded startup (see PortalManager::new_degraded) can
                // still have an event linked from a restored link note, and it
                // means the site could not be built at all -- `request_schedule`
                // builds against that same target and fails the same way, so
                // without this the button sticks on "Refreshing..." forever.
                match (
                    self.current_event_id.clone(),
                    self.uwhportal_client.is_some(),
                ) {
                    (Some(event_id), true) => {
                        if let AppState::GameDetailsPage(ref mut is_refreshing) = self.app_state {
                            *is_refreshing = true;
                        }
                        // request_schedule yields NoAction when it has no client to ask
                        // with; translate that into a refresh-finished signal so the
                        // "Refreshing..." button cannot stick. A request that fails
                        // yields EventFetchFailed, which clears it too.
                        //
                        // The team names are asked for alongside and left out of that
                        // translation: the button waits for the schedule only.
                        let teams = self.request_teams_list(event_id.clone());
                        let schedule = self.request_schedule(event_id).map(|msg| match msg {
                            Message::NoAction => Message::PortalRefreshFinished,
                            other => other,
                        });
                        Task::batch([teams, schedule])
                    }
                    (Some(_), false) => {
                        // Degraded mode: the button is live (the login is not
                        // the problem) but there is nothing to fetch with. Log
                        // it — a press that does nothing is otherwise invisible
                        // in a support log.
                        warn!("REFRESH pressed but no portal client was started; nothing to fetch");
                        Task::none()
                    }
                    _ => Task::none(),
                }
            }
            Message::PortalRefreshFinished => {
                // The refresh ended without a schedule (failure path). Stop the
                // REFRESH spinner; the success path clears it in RecvSchedule.
                if let AppState::GameDetailsPage(ref mut is_refreshing) = self.app_state {
                    *is_refreshing = false;
                }
                Task::none()
            }
            Message::ShowWarnings => {
                self.app_state = AppState::WarningsSummaryPage {
                    foul_line: 0,
                    warning_line: 0,
                };
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::ShowSummaryFrom { list, line } => {
                show_summary_from(&mut self.app_state, list, line);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::EditGameConfig => self.enter_game_config(ConfigPage::Main),
            Message::EditGameConfigPage(page) => self.enter_game_config(page),
            Message::CycleDisplayMode => {
                let next = self.config.display_mode.next();
                self.config.display_mode = next;
                crate::app::theme::set_display_mode(next);
                self.persist_config();
                // Deliberately no window work here: a display-mode change is a
                // palette change and nothing else. Forcing a repaint by leaving
                // and re-entering fullscreen used to live here, but that is a
                // real surface resize — it re-laid-out the whole UI and left the
                // window at the wrong height on the Pi, moving every element
                // sized as a share of that height. The window background is now
                // a drawn element (see `window_background_container`), so the
                // repaint happens on its own.
                Task::none()
            }
            Message::ChangeConfigPage(new_page) => {
                // Mid-game the whole Language page is refused (PO decision
                // 2026-12-01): a font-family change restarts the app and would
                // lose the game, and one rule for the whole page is simpler.
                if new_page == ConfigPage::Language
                    && restart_locked_by_game(self.tm.lock().current_period())
                {
                    self.app_state = AppState::ConfirmationPage(
                        ConfirmationKind::RestartLockedByGame(ConfigPage::Main),
                    );
                    trace!("AppState changed to {:?}", self.app_state);
                    return Task::none();
                }
                if let AppState::EditGameConfig(ref mut page) = self.app_state {
                    if new_page == ConfigPage::Language {
                        let current =
                            Language::from_lang_id(&crate::LANGUAGE_LOADER.current_languages()[0]);
                        let settings = self.edited_settings.as_mut().unwrap();
                        settings.original_language = Some(current);
                        settings.pending_language = Some(current);
                    }
                    *page = new_page;
                } else {
                    unreachable!();
                }
                self.capture_snapshot_for(new_page);
                trace!("AppState changed to {:?}", self.app_state);
                if new_page == ConfigPage::Game {
                    self.look_for_event_list()
                } else {
                    Task::none()
                }
            }
            Message::LookForEventList => self.look_for_event_list(),
            Message::ApplyConfigPage(page) => {
                // Reject an unusable SITE address before anything else, and in
                // particular before `apply_guard`: otherwise the results-waiting
                // warning could come first, SWITCH ANYWAY would discard the
                // results, and the re-entered APPLY would then reject the address
                // — the results gone and nothing switched. Rejected here rather
                // than left to fail later: an operator on the pool deck cannot
                // debug a URL mid-game. The page stays open with the message and
                // nothing is committed.
                let url = self
                    .edited_settings
                    .as_ref()
                    .map(|edited| edited.custom_site.url.as_str());
                if url.is_some_and(|url| apply_rejects_address(page, url)) {
                    self.app_state = AppState::EditGameConfig(ConfigPage::CustomSite(true));
                    trace!("AppState changed to {:?}", self.app_state);
                    return Task::none();
                }
                // Decide up front whether this APPLY moves the refbox to a
                // different site or changes the source, and refuse or warn
                // before anything is committed, so either leaves every edit
                // staged exactly as it was left. See `apply_guard`.
                let new_site = self.pending_site_change(page);
                let (moves_site, changes_source) = self.apply_switch_facts(page);
                // Bound to a local so the lock guard ends here.
                let game_in_progress = self.tm.lock().current_period() != GamePeriod::BetweenGames;
                let results_queued = self.portal_manager.has_queued_items();
                match apply_guard(moves_site, changes_source, game_in_progress, results_queued) {
                    ApplyGuard::RefusedByGame => {
                        self.app_state =
                            AppState::ConfirmationPage(ConfirmationKind::SiteLockedByGame(page));
                        trace!("AppState changed to {:?}", self.app_state);
                        return Task::none();
                    }
                    ApplyGuard::WarnResultsWaiting => {
                        self.app_state = AppState::ConfirmationPage(
                            ConfirmationKind::ResultsWaiting(PendingSwitch::Apply(page)),
                        );
                        trace!("AppState changed to {:?}", self.app_state);
                        return Task::none();
                    }
                    ApplyGuard::Proceed => {}
                }
                match page {
                    ConfigPage::App => {
                        if let Some(kind) = self.apply_app_options() {
                            self.app_state = AppState::ConfirmationPage(kind);
                            trace!("AppState changed to {:?}", self.app_state);
                            return Task::none();
                        }
                    }
                    ConfigPage::Display => self.apply_display_options(),
                    ConfigPage::Sound => self.apply_sound_options(),
                    ConfigPage::Remotes(_, _) => self.apply_remote_options(),
                    ConfigPage::Game => {
                        if let Some(kind) = self.apply_game_options() {
                            self.app_state = AppState::ConfirmationPage(kind);
                            trace!("AppState changed to {:?}", self.app_state);
                            return Task::none();
                        }
                        // Reached only when the apply committed outright.
                        self.commit_court_count();
                    }
                    ConfigPage::Language | ConfigPage::Main | ConfigPage::User => {
                        // Language uses its own LanguageSelectComplete path. Main
                        // and User are navigation-only and should never receive
                        // Apply.
                        return Task::none();
                    }
                    ConfigPage::Buzzer => {
                        let bs = self.edited_settings.as_ref().map(|e| e.sound.buzzer_sound);
                        if let Some(bs) = bs {
                            self.config.sound.buzzer_sound = bs;
                        }
                        self.sound.update_settings(self.config.sound.clone());
                    }
                    ConfigPage::CustomSite(_) => {
                        // why this cannot panic: the SITE editor is only
                        // reachable from the Game Options editor, which
                        // populates `edited_settings` before it can be drawn.
                        // This is the idiom the rest of this file uses for the
                        // same value; defaulting an absent one instead would
                        // mean saving a blank site over the operator's address.
                        let site = self.edited_settings.as_ref().unwrap().custom_site.clone();
                        // An unusable address was rejected at the top of this
                        // handler, before `apply_guard`.
                        debug_assert!(!apply_rejects_address(page, &site.url));
                        self.config.custom_site = site;
                        // This page is only reachable with CUSTOM chosen, so
                        // applying an address here is an unambiguous "use this
                        // site" — `pending_site_change` already says as much. The
                        // source has to be committed with it, or the adoption
                        // below cannot fire: coming back from MANUAL it is the
                        // committed source that is still Manual, which left the
                        // operator with a valid address on screen, a greyed APPLY
                        // on the Game page, and no way back to their own site.
                        self.commit_source(GameSource::Custom);
                    }
                }
                // Committed without a refusal, so the site the operator just
                // chose becomes the one the refbox talks to — no restart.
                //
                // Three things about the order below are load-bearing, and the
                // compiler enforces none of them:
                //
                // 1. The repoint must come before the adoption.
                //    `adopt_custom_event` fetches teams and the schedule
                //    through the live client, so adopting first would pull the
                //    new event's data from the *previous* site — the silent
                //    mismatch this feature exists to remove — or 401 against it.
                // 2. `commit_source` must come before the adoption test, which
                //    reads the committed `self.source`. The other way round it
                //    sees the pre-apply value and skips adoption, which is the
                //    MANUAL -> CUSTOM dead end that left the operator with a
                //    valid address on screen and no usable control.
                // 3. Every early return in the match above skips this block
                //    entirely, and three unrelated mechanisms are all that keep
                //    a pending repoint from reaching one:
                //    - The Game arm's four confirmations. Three require a game
                //      in progress, which `apply_guard` has already turned
                //      back for any APPLY that moves the site; the fourth
                //      requires the incomplete remote state that leaves the
                //      Game page's APPLY with no press action.
                //    - The App arm's `PortalTenantSwitch`, whose
                //      `RestartAndApply` handler commits the new source without
                //      repointing the live client, and is safe only because it
                //      always ends in a restart, and the restart rebuilds the
                //      client from the committed config.
                //    - Language/Main/User and the unusable-address exit, where
                //      no repoint can be pending at all: `pending_site_change`
                //      answers `None` for those pages, and `site_target`
                //      answers `None` for an address that will not parse.
                //    Weaken any of the three and an APPLY can commit a new
                //    source while the refbox goes on talking to the old site.
                //    See `apply_guard`.
                let mut task = Task::none();
                let moved_to_custom = new_site
                    .as_ref()
                    .is_some_and(|t| t.kind == SiteKind::Custom);
                let moved_to_portal = new_site
                    .as_ref()
                    .is_some_and(|t| t.kind == SiteKind::Portal);
                if let Some(target) = new_site {
                    self.repoint_client(target);
                    task = self.refresh_token_indicator();
                }
                // Adopt the custom site's event either when the site itself just
                // changed, or when CUSTOM is in use with no event yet — the
                // second covers coming back from MANUAL, which clears the event
                // while leaving the site address untouched.
                if moved_to_custom
                    || (self.source == GameSource::Custom && self.current_event_id.is_none())
                {
                    task = Task::batch(vec![task, self.adopt_custom_event()]);
                    // Re-seed the token indicator now that an event exists to
                    // check against. Changing source resets it to the rejected
                    // state, and until this line there was nothing to verify it
                    // with, so it would have sat there with a good saved token
                    // — keeping the court and game pickers greyed and the Game
                    // page's APPLY blocked for a reason that was an artifact.
                    task = Task::batch(vec![task, self.refresh_token_indicator()]);
                }
                // The refbox has just moved onto the portal, so the event the
                // operator staged before the move can finally be fetched. This
                // is the other half of the guard in `ParameterSelected::Event`:
                // that skipped the fetch because the client was elsewhere, and
                // without this line the operator is left with an event selected,
                // COURT stuck on "loading" and no control that would fill it.
                //
                // Gated on `moved_to_portal`, not `self.source`, so this does
                // not re-run on every later APPLY once the refbox is already on
                // the portal — only the APPLY that actually repoints the client
                // fires it. The `site_serves` conjunct still earns its place:
                // `repoint_client` returns early without updating
                // `self.current_site` when `build_site_client` fails, so a
                // Portal-committed source can still be talking to a stale
                // client, and the fetch must stay suppressed in that case too.
                if moved_to_portal && site_serves(self.current_site.kind, GameSource::Portal) {
                    if let Some(event_id) = self.current_event_id.clone() {
                        task = Task::batch(vec![
                            task,
                            self.request_teams_list(event_id.clone()),
                            self.request_schedule(event_id),
                        ]);
                    }
                }
                self.page_entry_snapshot = None;
                self.persist_config();
                // Keep the link note in step with the committed portal fields
                // (link/unlink, court, game) so a relaunch restores the right
                // state — or deletes the note when the portal was switched off.
                self.persist_link_session();
                self.navigate_to_parent(page);
                task
            }
            Message::CancelConfigPage(page) => {
                let task = self.revert_from_snapshot();
                self.navigate_to_parent(page);
                task
            }
            Message::OpenUpdatesPage => {
                // Open mid-game too (PO decision 2026-12-07): checking for an
                // update restarts nothing. Each step that does restart (Install,
                // the swap after the download, Revert) refuses on its own.
                let backup = self.find_update_backup();
                self.update_backup_version = backup
                    .as_ref()
                    .and_then(|p| crate::updater::swap::backup_version(p));
                self.pending_update = None;
                self.app_state = AppState::Updates {
                    state: UpdateUiState::Unknown,
                    backup_available: backup.is_some(),
                };
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::UpdatesCheck => {
                // Defence in depth behind the view-level gate in `make_updates_page`:
                // the check button isn't rendered off the Pi, but a future emitter
                // (auto-check, CLI flag, shortcut) must not be able to reach the
                // network for an update this build could never install.
                if !crate::updater::release::self_update_supported() {
                    warn!("Ignoring UpdatesCheck: self-update is not supported on this build");
                    return Task::none();
                }
                if let AppState::Updates { ref mut state, .. } = self.app_state {
                    *state = UpdateUiState::Checking;
                }
                Task::future(async move {
                    match crate::updater::net::check_latest().await {
                        Ok(info) => Message::UpdatesCheckDone(Ok(info)),
                        Err(e) => Message::UpdatesCheckDone(Err(updater_err_to_ui(e))),
                    }
                })
            }
            Message::UpdatesCheckDone(result) => {
                // Drop a stale result if the operator left the page or cancelled.
                if !matches!(
                    self.app_state,
                    AppState::Updates {
                        state: UpdateUiState::Checking,
                        ..
                    }
                ) {
                    return Task::none();
                }
                if let AppState::Updates { ref mut state, .. } = self.app_state {
                    match result {
                        Ok(info) => {
                            // The current crate version is a compile-time-constant valid
                            // semver, so parsing it is expected to succeed; a parse failure
                            // is treated as "not newer" rather than panicking.
                            let newer = match crate::updater::version::Version::parse(env!(
                                "CARGO_PKG_VERSION"
                            )) {
                                Some(current) => {
                                    info.version.cmp_to(&current) == std::cmp::Ordering::Greater
                                }
                                None => false,
                            };
                            if newer {
                                self.pending_update = Some(info);
                                *state = UpdateUiState::UpdateAvailable;
                            } else {
                                self.pending_update = None;
                                *state = UpdateUiState::UpToDate;
                            }
                        }
                        Err(e) => *state = UpdateUiState::Error(e),
                    }
                }
                Task::none()
            }
            Message::UpdatesConfirmInstall => {
                // Defence in depth behind the view-level gate in `make_updates_page`:
                // the install button isn't rendered off the Pi, but a future emitter
                // must not be able to reach the installer for an update this build
                // could never install.
                if !crate::updater::release::self_update_supported() {
                    warn!(
                        "Ignoring UpdatesConfirmInstall: self-update is not supported on this build"
                    );
                    return Task::none();
                }
                // Triggered by the Install button in the bottom-right of the
                // footer when an update is available. Re-check at the moment of
                // install: the break clock can start a game while the operator is
                // on this page, and the restart that follows would lose it.
                if restart_locked_by_game(self.tm.lock().current_period()) {
                    self.app_state = AppState::ConfirmationPage(
                        ConfirmationKind::RestartLockedByGame(ConfigPage::App),
                    );
                    trace!("AppState changed to {:?}", self.app_state);
                    return Task::none();
                }
                let info = self.pending_update.clone();
                let temp = self.updater_temp_path();
                match (info, temp) {
                    (Some(info), Some(temp)) => {
                        if let AppState::Updates { ref mut state, .. } = self.app_state {
                            *state = UpdateUiState::Downloading;
                        }
                        let binary_url = info.binary_url.clone();
                        let checksum_url = info.checksum_url.clone();
                        Task::future(async move {
                            if let Err(e) =
                                crate::updater::net::download_to(&binary_url, &temp).await
                            {
                                return Message::UpdatesDownloaded(Err(updater_err_to_ui(e)));
                            }
                            match crate::updater::net::fetch_text(&checksum_url).await {
                                Ok(text) => {
                                    // The checksum file is "<hex>" (possibly "<hex>  name").
                                    let sum =
                                        text.split_whitespace().next().unwrap_or("").to_string();
                                    Message::UpdatesDownloaded(Ok(sum))
                                }
                                Err(e) => Message::UpdatesDownloaded(Err(updater_err_to_ui(e))),
                            }
                        })
                    }
                    _ => {
                        if let AppState::Updates { ref mut state, .. } = self.app_state {
                            *state = UpdateUiState::Error(UpdateUiError::BadDownload);
                        }
                        Task::none()
                    }
                }
            }
            Message::UpdatesDownloaded(result) => {
                // Drop a stale result if the operator left the page or cancelled
                // (Cancel during download must not proceed to verify/swap).
                if !matches!(
                    self.app_state,
                    AppState::Updates {
                        state: UpdateUiState::Downloading,
                        ..
                    }
                ) {
                    return Task::none();
                }
                match result {
                    Ok(checksum) => {
                        if let AppState::Updates { ref mut state, .. } = self.app_state {
                            *state = UpdateUiState::Verifying;
                        }
                        match self.updater_temp_path() {
                            Some(temp) => Task::future(async move {
                                let ok = tokio::task::spawn_blocking(move || {
                                    crate::updater::verify::verify_sha256(&temp, &checksum)
                                        .unwrap_or(false)
                                })
                                .await
                                .unwrap_or(false);
                                if ok {
                                    Message::UpdatesVerified(Ok(()))
                                } else {
                                    Message::UpdatesVerified(Err(UpdateUiError::BadDownload))
                                }
                            }),
                            None => {
                                if let AppState::Updates { ref mut state, .. } = self.app_state {
                                    *state = UpdateUiState::Error(UpdateUiError::BadDownload);
                                }
                                Task::none()
                            }
                        }
                    }
                    Err(e) => {
                        if let AppState::Updates { ref mut state, .. } = self.app_state {
                            *state = UpdateUiState::Error(e);
                        }
                        Task::none()
                    }
                }
            }
            Message::UpdatesVerified(result) => {
                // Drop a stale result if the operator left the page or cancelled
                // (Cancel during verify must not proceed to the binary swap).
                if !matches!(
                    self.app_state,
                    AppState::Updates {
                        state: UpdateUiState::Verifying,
                        ..
                    }
                ) {
                    return Task::none();
                }
                match result {
                    Ok(()) => {
                        // Re-check before the swap: the download can take minutes,
                        // the break clock can start a game meanwhile, and the
                        // restart that follows would lose it. Only the temp
                        // download exists yet, so refusing here changes nothing.
                        if restart_locked_by_game(self.tm.lock().current_period()) {
                            self.app_state = AppState::ConfirmationPage(
                                ConfirmationKind::RestartLockedByGame(ConfigPage::App),
                            );
                            trace!("AppState changed to {:?}", self.app_state);
                            return Task::none();
                        }
                        let temp = self.updater_temp_path();
                        let install = self.install_path.clone();
                        let trying = self.pending_update.as_ref().map(|r| r.version);
                        let prev =
                            crate::updater::version::Version::parse(env!("CARGO_PKG_VERSION"));
                        let config_dir = self.config_dir.clone();
                        let argv = self.restart_argv.clone();
                        match (temp, install, trying, prev) {
                            (Some(temp), Some(install), Some(trying), Some(prev)) => {
                                if let AppState::Updates { ref mut state, .. } = self.app_state {
                                    *state = UpdateUiState::Installing;
                                }
                                Task::future(async move {
                                    let result = tokio::task::spawn_blocking(
                                        move || -> std::result::Result<(), UpdateUiError> {
                                            // Smoke test: the downloaded binary must start on this
                                            // machine (--self-check exits 0 before opening a window
                                            // or binding ports). Pass the replay argv it would be
                                            // restarted with; --self-check short-circuits before
                                            // those take effect.
                                            let ok = std::process::Command::new(&temp)
                                                .arg("--self-check")
                                                .args(&argv)
                                                .stdin(std::process::Stdio::null())
                                                .status()
                                                .map(|s| s.success())
                                                .unwrap_or(false);
                                            if !ok {
                                                return Err(UpdateUiError::BadDownload);
                                            }
                                            crate::updater::swap::swap_in_place(
                                                &install, &temp, &prev,
                                            )
                                            .map_err(|e| updater_io_to_ui(&e))?;
                                            // Best-effort: a failed marker write means the new
                                            // binary won't auto-revert, but it passed the smoke
                                            // test, so proceed with the restart.
                                            if let Err(e) = crate::updater::marker::write_trial(
                                                &config_dir,
                                                &trying,
                                                &prev,
                                            ) {
                                                warn!("Failed to write update trial marker: {e}");
                                            }
                                            Ok(())
                                        },
                                    )
                                    .await
                                    .unwrap_or(Err(UpdateUiError::BadDownload));
                                    Message::UpdatesInstalled(result)
                                })
                            }
                            _ => {
                                if let AppState::Updates { ref mut state, .. } = self.app_state {
                                    *state = UpdateUiState::Error(UpdateUiError::BadDownload);
                                }
                                Task::none()
                            }
                        }
                    }
                    Err(e) => {
                        if let AppState::Updates { ref mut state, .. } = self.app_state {
                            *state = UpdateUiState::Error(e);
                        }
                        Task::none()
                    }
                }
            }
            Message::UpdatesInstalled(result) => match result {
                Ok(()) => {
                    if let AppState::Updates {
                        ref mut state,
                        ref mut backup_available,
                    } = self.app_state
                    {
                        *state = UpdateUiState::Restarting;
                        *backup_available = true;
                    }
                    self.update_backup_version =
                        crate::updater::version::Version::parse(env!("CARGO_PKG_VERSION"));
                    for mut child in self.sim_children.drain(..) {
                        let _ = child.kill();
                    }
                    RESTART_PENDING.store(true, Ordering::Relaxed);
                    iced::exit()
                }
                Err(e) => {
                    if let AppState::Updates { ref mut state, .. } = self.app_state {
                        *state = UpdateUiState::Error(e);
                    }
                    Task::none()
                }
            },
            Message::UpdatesRevert => {
                if let AppState::Updates { ref mut state, .. } = self.app_state {
                    *state = UpdateUiState::RevertConfirm;
                }
                Task::none()
            }
            Message::UpdatesConfirmRevert => {
                // Re-check at the moment of revert: the break clock can start a
                // game while the operator is on this page, and the restart that
                // follows would lose it. Before `clear_trial`, so nothing changes.
                if restart_locked_by_game(self.tm.lock().current_period()) {
                    self.app_state = AppState::ConfirmationPage(
                        ConfirmationKind::RestartLockedByGame(ConfigPage::App),
                    );
                    trace!("AppState changed to {:?}", self.app_state);
                    return Task::none();
                }
                let backup = self.find_update_backup();
                let install = self.install_path.clone();
                match (backup, install) {
                    (Some(backup), Some(install)) => {
                        // Clear the trial marker first so reverting can't itself be
                        // mistaken for a failed trial and auto-reverted on next boot.
                        let _ = crate::updater::marker::clear_trial(&self.config_dir);
                        match crate::updater::swap::revert(&install, &backup) {
                            Ok(()) => {
                                // Record the rollback before the tracked backup
                                // version is cleared. The running binary is the
                                // version being reverted *from*; `update_backup_version`
                                // is the one being restored *to*.
                                if let (Some(from), Some(to)) = (
                                    crate::updater::version::Version::parse(env!(
                                        "CARGO_PKG_VERSION"
                                    )),
                                    self.update_backup_version,
                                ) {
                                    info!("Reverted update: v{from} -> v{to}; restarting to apply");
                                }
                                if let AppState::Updates {
                                    ref mut state,
                                    ref mut backup_available,
                                } = self.app_state
                                {
                                    *state = UpdateUiState::Restarting;
                                    *backup_available = false;
                                }
                                self.update_backup_version = None;
                                for mut child in self.sim_children.drain(..) {
                                    let _ = child.kill();
                                }
                                RESTART_PENDING.store(true, Ordering::Relaxed);
                                iced::exit()
                            }
                            Err(e) => {
                                if let AppState::Updates { ref mut state, .. } = self.app_state {
                                    *state = UpdateUiState::Error(updater_io_to_ui(&e));
                                }
                                Task::none()
                            }
                        }
                    }
                    _ => {
                        if let AppState::Updates { ref mut state, .. } = self.app_state {
                            *state = UpdateUiState::Error(UpdateUiError::BadDownload);
                        }
                        Task::none()
                    }
                }
            }
            Message::UpdatesBack => {
                if let AppState::Updates { ref mut state, .. } = self.app_state {
                    match state {
                        UpdateUiState::Checking => *state = UpdateUiState::Unknown,
                        UpdateUiState::Downloading
                        | UpdateUiState::Verifying
                        | UpdateUiState::Installing => *state = UpdateUiState::UpdateAvailable,
                        UpdateUiState::RevertConfirm => *state = UpdateUiState::Unknown,
                        UpdateUiState::Restarting => {} // disabled — no-op
                        UpdateUiState::RolledBack => {
                            // The rollback notice was shown at startup, not reached
                            // from settings, so Back goes where startup would have.
                            self.app_state = home_page(self.config.mode);
                            trace!("AppState changed to {:?}", self.app_state);
                        }
                        UpdateUiState::Unknown
                        | UpdateUiState::UpToDate
                        | UpdateUiState::UpdateAvailable
                        | UpdateUiState::Error(_) => {
                            self.app_state = settings_page_or_home(
                                ConfigPage::App,
                                self.edited_settings.is_some(),
                                self.config.mode,
                            );
                            trace!("AppState changed to {:?}", self.app_state);
                        }
                    }
                }
                Task::none()
            }
            Message::UpdaterHealthyCheck => {
                // The app processed this message ~20s after launch, so it started
                // healthily. A trial marker still present here means this is the
                // first healthy run of a freshly self-installed binary, so record
                // the version change before clearing the marker below. (`trying` is
                // the version now running; `backup` is the one it replaced.)
                if let Some((trying, backup)) =
                    crate::updater::marker::trial_versions(&self.config_dir)
                {
                    info!("Self-update succeeded: now running v{trying} (updated from v{backup})");
                }
                // Clear any update trial marker so a later boot is not mistaken for
                // a failed trial. Idempotent / no-op if absent.
                if let Err(e) = crate::updater::marker::clear_trial(&self.config_dir) {
                    warn!("Failed to clear update trial marker: {e}");
                }
                Task::none()
            }
            Message::ConfigEditComplete => {
                // Per-page Apply/Cancel chrome is the only commit path after ADR 009
                // Tasks 8-13. ConfigEditComplete only fires `canceled: true` now (from
                // the Settings Main back button and other escape paths); it just exits
                // settings and drops the in-flight edit buffer.
                //
                // BeepTest mode no longer routes through EditGameConfig (it has its
                // own Settings hierarchy), so this exit path always returns to MainPage.
                self.close_settings()
            }
            Message::EditParameter(param) => {
                // Seed the editor from the in-progress edits when present (mirroring
                // the single_half handling below), so reopening a parameter shows the
                // value the operator just entered rather than the last-saved one.
                let config = self
                    .edited_settings
                    .as_ref()
                    .map(|s| &s.config)
                    .unwrap_or(&self.config.game);
                let single_half = config.single_half;
                let dur = match param {
                    LengthParameter::Half => config.half_play_duration,
                    LengthParameter::HalfTime => config.half_time_duration,
                    LengthParameter::GameBlock => config.game_block,
                    LengthParameter::MinimumBetweenGame => config.minimum_break,
                    LengthParameter::PreOvertime => config.pre_overtime_break,
                    LengthParameter::OvertimeHalf => config.ot_half_play_duration,
                    LengthParameter::OvertimeHalfTime => config.ot_half_time_duration,
                    LengthParameter::PreSuddenDeath => config.pre_sudden_death_duration,
                };
                self.app_state = AppState::ParameterEditor(param, dur, single_half);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::EditCountdown => {
                // why this cannot panic: EditCountdown is sent only by a tile on
                // App Options, which is drawn from `edited_settings`.
                //
                // The App page's entry snapshot is deliberately left alone, here
                // and on the way back: it is what APPLY on App Options compares
                // against to see the staged countdown change.
                self.app_state = countdown_editor_for(self.edited_settings.as_ref().unwrap());
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::EditSuddenDeath => {
                // Seeded like `EditParameter`: from the Game page's staged edit
                // when present, so reopening shows what the operator just chose.
                let config = self
                    .edited_settings
                    .as_ref()
                    .map(|s| &s.config)
                    .unwrap_or(&self.config.game);
                self.app_state = AppState::SuddenDeathEditor(sudden_death_edit_seed(config));
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::SetSuddenDeathAllowed(allowed) => {
                if let AppState::SuddenDeathEditor(ref mut edit) = self.app_state {
                    edit.allowed = allowed;
                    trace!("AppState changed to {:?}", self.app_state);
                }
                Task::none()
            }
            Message::SetSuddenDeathMaxSet(max_set) => {
                if let AppState::SuddenDeathEditor(ref mut edit) = self.app_state {
                    edit.max_set = max_set;
                    trace!("AppState changed to {:?}", self.app_state);
                }
                Task::none()
            }
            Message::SelectParameter(param) => {
                let index = match param {
                    ListableParameter::Event => Some(0),
                    ListableParameter::Court => Some(0),
                    // Reads the STAGED schedule, the same list the picker
                    // draws (`build_list_selector_page`), so the stored start
                    // matches the rows on screen.
                    ListableParameter::Game => self.edited_settings.as_ref().and_then(|edit| {
                        let schedule = edit.schedule.as_ref()?;
                        let court = edit.current_court.as_ref()?;
                        let court_games = schedule
                            .games
                            .iter()
                            .filter(|(_, game)| &game.court == court)
                            .map(|(game_num, _)| game_num.as_str());
                        Some(game_picker_start(court_games, &edit.game_number))
                    }),
                }
                .unwrap_or(0);
                self.app_state = AppState::ParameterList(param, index);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::ParameterEditComplete { canceled } => {
                let mut task = Task::none();
                if !canceled {
                    match self.app_state {
                        AppState::ParameterEditor(param, dur, single_half) => {
                            let edited_settings = self.edited_settings.as_mut().unwrap();
                            match param {
                                LengthParameter::Half => {
                                    edited_settings.config.half_play_duration = dur;
                                    edited_settings.config.single_half = single_half;
                                }
                                LengthParameter::HalfTime => {
                                    edited_settings.config.half_time_duration = dur
                                }
                                LengthParameter::GameBlock => {
                                    edited_settings.config.game_block = dur
                                }
                                LengthParameter::MinimumBetweenGame => {
                                    edited_settings.config.minimum_break = dur
                                }
                                LengthParameter::PreOvertime => {
                                    edited_settings.config.pre_overtime_break = dur
                                }
                                LengthParameter::OvertimeHalf => {
                                    edited_settings.config.ot_half_play_duration = dur
                                }
                                LengthParameter::OvertimeHalfTime => {
                                    edited_settings.config.ot_half_time_duration = dur
                                }
                                LengthParameter::PreSuddenDeath => {
                                    edited_settings.config.pre_sudden_death_duration = dur
                                }
                            }
                        }
                        AppState::KeypadPage(KeypadPage::GameNumber(courts), num) => {
                            let edited_settings = self.edited_settings.as_mut().unwrap();
                            edited_settings.game_number =
                                game_number_after_edit(num, &edited_settings.game_number);
                            edited_settings.courts = courts;
                        }
                        AppState::KeypadPage(KeypadPage::TeamTimeouts(len, per_half), num) => {
                            let edited_settings = self.edited_settings.as_mut().unwrap();
                            edited_settings.config.team_timeout_duration = len;
                            edited_settings.config.num_team_timeouts_allowed = num as u16;
                            edited_settings.config.timeouts_counted_per_half = per_half;
                        }
                        AppState::KeypadPage(
                            KeypadPage::PortalLogin(_, ref mut requested),
                            code,
                        ) => {
                            // Normally reached from Game Options, with the
                            // just-picked event held in edited_settings. With
                            // edited_settings None it could only be reached if
                            // the app has a linked event, which is then used;
                            // a login answer no longer changes the screen once
                            // Settings is closed, so that route is not reached
                            // in normal use. With no event at all, nothing is
                            // sent (and nothing panics), and the page is left
                            // as CANCEL leaves it.
                            match login_event(
                                self.edited_settings
                                    .as_ref()
                                    .and_then(|s| s.current_event_id.as_ref()),
                                self.current_event_id.as_ref(),
                            ) {
                                Some(event_id) => {
                                    *requested = true;
                                    if let Some(ref mut settings) = self.edited_settings {
                                        settings.token_status = TokenStatus::Checking;
                                    }
                                    task = self.request_uwhportal_token(&event_id, code);
                                }
                                None => {
                                    warn!("Login code not sent: no event is selected or linked")
                                }
                            }
                        }
                        AppState::CountdownEditor {
                            show_countdown,
                            audible_countdown,
                        } => stage_countdown_edit(
                            // why this cannot panic: the countdown page is opened
                            // only by `EditCountdown`, from App Options, while
                            // `edited_settings` is populated; every path that
                            // clears it also moves `app_state` off this page.
                            self.edited_settings.as_mut().unwrap(),
                            show_countdown,
                            audible_countdown,
                        ),
                        AppState::SuddenDeathEditor(edit) => sudden_death_edit_commit(
                            edit,
                            // why this cannot panic: the SUDDEN DEATH page is
                            // opened only by `EditSuddenDeath`, from Game Options,
                            // while `edited_settings` is populated; every path
                            // that clears it also moves `app_state` off this page.
                            &mut self.edited_settings.as_mut().unwrap().config,
                        ),
                        _ => unreachable!(),
                    }
                }

                // Where to land after Done depends on which path the operator
                // took to the keypad. The PortalLogin keypad reached from the
                // portal-detail flow has no edit-config session to return to,
                // so we route back to the detail page directly (Unit 7's
                // new branch). The RecvPortalToken handler will replace
                // this once the network request completes. All in-settings
                // routes return to Game Options per ADR 009 (Unit 3's
                // redesign of the post-keypad landing).
                let next_state = match self.app_state {
                    AppState::ParameterEditor(_, _, _) => {
                        AppState::EditGameConfig(ConfigPage::Game)
                    }
                    // Set directly, like the countdown page below: the Game
                    // page's entry snapshot must stay the one taken when it
                    // opened, or the staged change would look like no change.
                    AppState::SuddenDeathEditor(_) => AppState::EditGameConfig(ConfigPage::Game),
                    // Set directly, not through a page change: re-capturing the
                    // App page's entry snapshot here would make the staged
                    // countdown change look like no change, and APPLY would
                    // never enable.
                    AppState::CountdownEditor { .. } => AppState::EditGameConfig(ConfigPage::App),
                    AppState::KeypadPage(KeypadPage::GameNumber(_), _) => {
                        AppState::EditGameConfig(ConfigPage::Game)
                    }
                    AppState::KeypadPage(KeypadPage::TeamTimeouts(_, _), _) => {
                        AppState::EditGameConfig(ConfigPage::Game)
                    }
                    AppState::KeypadPage(KeypadPage::PortalLogin(_, _), _) => {
                        if self.edited_settings.is_some() {
                            AppState::EditGameConfig(ConfigPage::Game)
                        } else {
                            AppState::PortalDetailPage { scroll_index: 0 }
                        }
                    }
                    AppState::ParameterList(param, _) => match param {
                        ListableParameter::Game => AppState::EditGameConfig(ConfigPage::Game),
                        ListableParameter::Event | ListableParameter::Court => {
                            AppState::EditGameConfig(ConfigPage::Game)
                        }
                    },
                    _ => unreachable!(),
                };

                self.app_state = next_state;
                trace!("AppState changed to {:?}", self.app_state);
                task
            }
            Message::ParameterSelected(param, val) => {
                let task = match param {
                    ListableParameter::Event => {
                        let id = EventId::from_full(val).unwrap();
                        // why this cannot panic: the same precondition as the single
                        // borrow this replaces -- `ParameterSelected` is only reachable
                        // from a parameter list, which only exists while the editor does.
                        let edited_source = self.edited_settings.as_ref().unwrap().source;
                        // Whether the live client will actually be asked about
                        // this event — see `site_serves`. Shared by the token
                        // indicator below and the fetch batch at the end of
                        // this arm; both need the same answer.
                        let will_fetch = site_serves(self.current_site.kind, edited_source);
                        // Set the new event id and clear court / game number / schedule
                        // that were filtered by the previous event so the user re-picks
                        // against the new event's data.
                        // why this cannot panic: `ParameterSelected` is only reachable from a
                        // parameter list, which only exists while the editor does -- the same
                        // precondition as the single borrow these four replaced.
                        self.edited_settings
                            .as_mut()
                            .unwrap()
                            .select_event(id.clone());

                        // Only resolve (or reset) the token indicator when a
                        // fetch will actually follow to settle it. Setting it to
                        // the checking state when the fetch is suppressed would
                        // promise a check that is not coming — the same untruth
                        // `EditableSettings::clear_for_remote_switch` avoids by
                        // resetting to the rejected state rather than `Checking`.
                        // Here, when suppressed, the previous verdict is left
                        // standing.
                        //
                        // A source button now moves the client at the tap, so
                        // the suppressed case is no longer "before the APPLY
                        // that repoints": what remains is a custom site with no
                        // usable address saved, where the SITE page's APPLY is
                        // what moves the client, or a repoint that failed.
                        if will_fetch {
                            // Whether a key is on file for the event just staged, read from the
                            // store. The shared client's key belongs to the linked event and says
                            // nothing about this one.
                            let have_key = self.uwhportal_client.is_some()
                                && key_for_event(
                                    &self.config,
                                    self.current_site.base_url.expose(),
                                    &id,
                                )
                                .is_some();
                            // why this cannot panic: see `select_event` above.
                            self.edited_settings.as_mut().unwrap().token_status = if have_key {
                                TokenStatus::Checking
                            } else {
                                TokenStatus::Rejected
                            };
                        }

                        if let Some(pools) = self
                            .events
                            .get(self.active_source(), &id)
                            .and_then(|e| e.courts.as_ref())
                        {
                            if pools.len() == 1 {
                                if let Some(ref mut edits) = self.edited_settings {
                                    edits.current_court = Some(pools[0].clone());
                                }
                            }
                        }
                        // Only fetch when the refbox is actually on this
                        // source's site. The source buttons move the client
                        // themselves now, so this is no longer the ordinary
                        // "chosen before the APPLY that moves it there" case —
                        // it is left for the two states where the client did
                        // not move: a custom site with no usable address (the
                        // SITE page's APPLY fetches instead) and a failed
                        // repoint.
                        if will_fetch {
                            Task::batch(vec![
                                self.check_uwhportal_auth(&id),
                                // Teams for this event only. They used to arrive in
                                // the batch fired from `RecvEventList` for every
                                // event at once; that burst is gone, so the game
                                // picker's team names now depend on this line.
                                self.request_teams_list(id.clone()),
                                self.request_schedule(id),
                            ])
                        } else {
                            Task::none()
                        }
                    }
                    ListableParameter::Court => {
                        // Set the new court and clear the game number that was filtered
                        // by the previous court so the user re-picks from the new
                        // court's filtered list.
                        // why this cannot panic: see the Event arm above.
                        self.edited_settings.as_mut().unwrap().select_court(val);
                        Task::none()
                    }
                    ListableParameter::Game => {
                        // why this cannot panic: see the Event arm above.
                        self.edited_settings.as_mut().unwrap().game_number = val;
                        Task::none()
                    }
                };

                let next_page = match param {
                    ListableParameter::Event
                    | ListableParameter::Court
                    | ListableParameter::Game => ConfigPage::Game,
                };

                self.app_state = AppState::EditGameConfig(next_page);
                trace!("AppState changed to {:?}", self.app_state);
                task
            }
            Message::ToggleBoolParameter(param) => {
                match param {
                    BoolGameParameter::TeamWarning => {
                        if let AppState::KeypadPage(
                            KeypadPage::WarningAdd {
                                ref mut team_warning,
                                ..
                            },
                            _,
                        ) = self.app_state
                        {
                            // Defense in depth: the view already greys the button with
                            // cap numbers off; the handler keeps the same rule.
                            if team_warning_toggle_allowed(self.config.collect_scorer_cap_num) {
                                *team_warning ^= true
                            }
                        } else {
                            unreachable!()
                        }
                        trace!("AppState changed to {:?}", self.app_state)
                    }

                    BoolGameParameter::TeamScore => {
                        if let AppState::KeypadPage(
                            KeypadPage::AddScore {
                                ref mut team_score, ..
                            },
                            ref mut player_num,
                        ) = self.app_state
                        {
                            *team_score ^= true;
                            if *team_score {
                                // The goal is the team's, so no player number
                                // may linger: the readout, the greyed panel and
                                // the score that gets recorded must agree.
                                *player_num = 0;
                            }
                        } else {
                            unreachable!()
                        }
                        trace!("AppState changed to {:?}", self.app_state)
                    }

                    BoolGameParameter::TimeoutsCountedPerHalf => {
                        if let AppState::KeypadPage(
                            KeypadPage::TeamTimeouts(_, ref mut per_half),
                            _,
                        ) = self.app_state
                        {
                            *per_half ^= true
                        } else {
                            unreachable!()
                        }
                        trace!("AppState changed to {:?}", self.app_state)
                    }

                    // Staged inside the LAST 10 SECONDS COUNTDOWN page, like
                    // SingleHalf below: they commit on its APPLY and are
                    // discarded on its CANCEL. That page is their only sender.
                    BoolGameParameter::HideTime | BoolGameParameter::AudibleCountdown
                        if matches!(self.app_state, AppState::CountdownEditor { .. }) =>
                    {
                        toggle_countdown_editor(&mut self.app_state, param);
                        trace!("AppState changed to {:?}", self.app_state)
                    }

                    BoolGameParameter::SingleHalf => {
                        // Staged inside the Half Length parameter editor (the
                        // 2 Halves / 1 Period selector), so flip the editor's
                        // staged bool in place — it commits on Done / discards
                        // on Cancel, like the edited Duration.
                        if let AppState::ParameterEditor(_, _, ref mut single_half) = self.app_state
                        {
                            *single_half ^= true
                        } else {
                            unreachable!()
                        }
                        trace!("AppState changed to {:?}", self.app_state)
                    }

                    _ => {
                        let edited_settings = self.edited_settings.as_mut().unwrap();
                        match param {
                            BoolGameParameter::OvertimeAllowed => {
                                edited_settings.config.overtime_allowed ^= true
                            }
                            BoolGameParameter::WhiteOnRight => {
                                edited_settings.white_on_right ^= true
                            }
                            BoolGameParameter::SoundEnabled => {
                                edited_settings.sound.sound_enabled ^= true
                            }
                            BoolGameParameter::RefAlertEnabled => {
                                edited_settings.sound.whistle_enabled ^= true
                            }
                            BoolGameParameter::AutoSoundStartPlay => {
                                edited_settings.sound.auto_sound_start_play ^= true
                            }
                            BoolGameParameter::AutoSoundStopPlay => {
                                edited_settings.sound.auto_sound_stop_play ^= true
                            }
                            BoolGameParameter::HideTime => edited_settings.hide_time ^= true,
                            BoolGameParameter::ScorerCapNum => {
                                edited_settings.collect_scorer_cap_num ^= true
                            }
                            BoolGameParameter::FoulsAndWarnings => {
                                edited_settings.track_fouls_and_warnings ^= true
                            }
                            BoolGameParameter::ForceKeypadNumbers => {
                                edited_settings.force_keypad_numbers ^= true
                            }
                            BoolGameParameter::ShowBehindScheduleTime => {
                                edited_settings.show_behind_schedule_time ^= true
                            }
                            BoolGameParameter::TeamWarning
                            | BoolGameParameter::TeamScore
                            | BoolGameParameter::TimeoutsCountedPerHalf
                            | BoolGameParameter::SingleHalf => {
                                unreachable!()
                            }
                            BoolGameParameter::ConfirmScore => {
                                edited_settings.confirm_score ^= true
                            }
                            BoolGameParameter::AudibleCountdown => {
                                edited_settings.audible_countdown ^= true
                            }
                            BoolGameParameter::LiveUpdates => edited_settings.live_updates ^= true,
                            BoolGameParameter::ManualAlarmEnabled => {
                                edited_settings.sound.manual_alarm_enabled ^= true
                            }
                        }
                    }
                };
                // No boolean parameter triggers a fetch any more: the only one
                // that did was the portal toggle, now Message::SelectGameSource.
                Task::none()
            }
            Message::CustomSiteUrlChanged(typed) => {
                let url = typed.into_inner();
                // why this cannot panic: the URL editor is only reachable from
                // the Game Options editor, which populates `edited_settings`
                // before it can be drawn.
                self.edited_settings.as_mut().unwrap().custom_site.url = url;
                // Typing clears a previous rejection: the operator is already
                // acting on it, so leaving the message up would be nagging.
                if let AppState::EditGameConfig(ConfigPage::CustomSite(true)) = self.app_state {
                    self.app_state = AppState::EditGameConfig(ConfigPage::CustomSite(false));
                }
                Task::none()
            }
            Message::SelectGameSource(new_source) => {
                // why this cannot panic: the source control is only reachable
                // from the Game Options editor, which populates
                // `edited_settings` before it can be drawn.
                let edited_settings = self.edited_settings.as_mut().unwrap();
                let was_using = edited_settings.uses_remote();
                edited_settings.source = new_source;

                // `remembered_remote` is deliberately NOT updated here. It is
                // recorded on Apply instead, from the source actually applied,
                // so a choice the operator cancels cannot survive as a hidden
                // preference. See the plan's deviation note.

                // Per ADR 017: on manual -> remote, start the pickers from a
                // blank slate.
                if !was_using && edited_settings.uses_remote() {
                    edited_settings.clear_for_remote_switch();
                }
                if was_using && !edited_settings.uses_remote() {
                    // remote -> manual drops the event, court and schedule. The
                    // number goes blank too, unless manual games are still in use:
                    // then it goes back to the one in use.
                    edited_settings.current_event_id = None;
                    edited_settings.current_court = None;
                    edited_settings.schedule = None;
                    edited_settings.game_number = if self.source == GameSource::Manual {
                        live_game_number(&self.tm.lock())
                    } else {
                        GameNumber::new()
                    };
                }

                // Refresh the list on every switch into PORTAL, including from
                // CUSTOM — which used to fetch nothing at all, because both
                // sources counted as "remote" and the transition fell between
                // the two branches above. That is what left the custom site's
                // event standing in the portal's picker. Deliberately NOT
                // conditioned on the previous source: an operator returning to
                // PORTAL wants the current list, and a stale one is what sent
                // them to a game that no longer exists.
                if new_source == GameSource::Portal {
                    self.request_event_list()
                } else {
                    Task::none()
                }
            }
            Message::SwitchGameSource(target) => {
                // Tapping the source already in use is not a switch: there is
                // nothing to move, nothing to clear and nothing to confirm.
                if target == self.source {
                    return Task::none();
                }
                // A game in progress, not merely a running clock: between
                // games the clock counts down to the next game and is running
                // by default, which is exactly when an operator sets the source
                // up. Same test `ApplyConfigPage` passes to `apply_guard`.
                //
                // Bound to a local rather than inlined into the `match` below:
                // the lock guard is a temporary that would otherwise live to the
                // end of the match block, and the switch arm needs `&mut self`
                // before then.
                let game_in_progress = self.tm.lock().current_period() != GamePeriod::BetweenGames;
                let results_queued = self.portal_manager.has_queued_items();
                // Completeness is judged on what is DISPLAYED — the staged
                // values in the editor. `selection_owned` is the same test the
                // GAME tile uses to decide whether to show a number at all, so
                // the prompt cannot fire over a game the operator cannot see.
                let fully_linked = self.edited_settings.as_ref().is_some_and(|edited| {
                    let client_serves_staged = site_serves(self.current_site.kind, edited.source);
                    let selection_owned = self
                        .events
                        .owns(edited.source, edited.current_event_id.as_ref())
                        && client_serves_staged;
                    selection_owned && !edited.uwhportal_incomplete()
                });
                match source_tap_outcome(game_in_progress, results_queued, fully_linked) {
                    // The refusal carries `ConfigPage::Game` so its one button
                    // returns the operator to the page the buttons live on; the
                    // warning's GO BACK lands there too (`return_page`).
                    SourceTapOutcome::RefusedByGame => {
                        self.app_state = AppState::ConfirmationPage(
                            ConfirmationKind::SiteLockedByGame(ConfigPage::Game),
                        );
                        trace!("AppState changed to {:?}", self.app_state);
                        Task::none()
                    }
                    SourceTapOutcome::WarnResultsWaiting => {
                        self.app_state = AppState::ConfirmationPage(
                            ConfirmationKind::ResultsWaiting(PendingSwitch::Tap(target)),
                        );
                        trace!("AppState changed to {:?}", self.app_state);
                        Task::none()
                    }
                    SourceTapOutcome::Confirm => {
                        self.app_state = AppState::ConfirmationPage(
                            ConfirmationKind::SourceSwitchClearsSelection(target),
                        );
                        trace!("AppState changed to {:?}", self.app_state);
                        Task::none()
                    }
                    SourceTapOutcome::SwitchNow => self.switch_to_source(target),
                }
            }
            Message::CycleParameter(param) => {
                // Mid-game the whole APP MODE button is refused (PO decision
                // 2026-12-01): a Hockey<->Rugby change restarts the app and would
                // lose the game, and one rule for the whole button is simpler than
                // refusing only some modes. Beep Test cycles its mode too, and
                // that must behave as before.
                if param == CyclingParameter::Mode
                    && matches!(self.app_state, AppState::EditGameConfig(_))
                    && restart_locked_by_game(self.tm.lock().current_period())
                {
                    self.app_state = AppState::ConfirmationPage(
                        ConfirmationKind::RestartLockedByGame(ConfigPage::App),
                    );
                    trace!("AppState changed to {:?}", self.app_state);
                    return Task::none();
                }
                let settings = &mut self.edited_settings.as_mut().unwrap();
                match param {
                    CyclingParameter::RemoteBuzzerSound(idx) => {
                        settings.sound.remotes[idx].sound.cycle()
                    }
                    CyclingParameter::AlertVolume => settings.sound.whistle_vol.cycle(),
                    CyclingParameter::AboveWaterVol => settings.sound.above_water_vol.cycle(),
                    CyclingParameter::UnderWaterVol => settings.sound.under_water_vol.cycle(),
                    CyclingParameter::Mode => settings.mode.cycle(),
                    CyclingParameter::Brightness => settings.brightness.cycle(),
                    CyclingParameter::FrontDisplayLayout => settings.front_display_layout.cycle(),
                }
                Task::none()
            }
            Message::SelectLanguage(lang) => {
                self.edited_settings.as_mut().unwrap().pending_language = Some(lang);
                Task::none()
            }
            Message::LanguageSelectComplete { canceled } => {
                let settings = self.edited_settings.as_mut().unwrap();
                if !canceled {
                    if let Some(lang) = settings.pending_language {
                        let original = settings.original_language.unwrap_or(Language::English);
                        let needs_restart = original.ui_font() != lang.ui_font();
                        // Re-check at the moment of restart: the break clock can
                        // start a game while the operator is on this page, and the
                        // restart would lose it. Before the language is written, and
                        // the pending choice is kept so the page still shows it.
                        if needs_restart && restart_locked_by_game(self.tm.lock().current_period())
                        {
                            self.app_state = AppState::ConfirmationPage(
                                ConfirmationKind::RestartLockedByGame(ConfigPage::Language),
                            );
                            trace!("AppState changed to {:?}", self.app_state);
                            return Task::none();
                        }
                        self.config.language = Some(lang);
                        if let Err(e) = confy::store(crate::APP_NAME, None, &self.config) {
                            error!("Failed to persist config: {e}");
                        }
                        if needs_restart {
                            // Kill every simulator child so they do not linger as
                            // orphans after the iced runtime closes its windows.
                            for mut child in self.sim_children.drain(..) {
                                let _ = child.kill();
                            }
                            // Mark the restart and let iced gracefully close its
                            // windows. `main()` will spawn a fresh copy of the
                            // exe after the iced runtime returns — this avoids
                            // the brief overlap of old and new windows that a
                            // synchronous `std::process::exit(0)` would produce.
                            RESTART_PENDING.store(true, Ordering::Relaxed);
                            return iced::exit();
                        }
                        // Apply the new language to the running UI (same font family, no restart needed).
                        crate::request_language(&crate::LANGUAGE_LOADER, &[lang.as_lang_id()]);
                    }
                }
                settings.pending_language = None;
                settings.original_language = None;
                // This path is only reachable from the hockey/rugby Language
                // sub-page inside EditGameConfig. BeepTest has its own
                // language picker (`BeepTestLanguageApply` /
                // `BeepTestLanguageCancel`) so it never lands here.
                if let AppState::EditGameConfig(ref mut page) = self.app_state {
                    *page = ConfigPage::Main;
                }
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::SelectBuzzer(sound) => {
                if let Some(edited) = self.edited_settings.as_mut() {
                    edited.sound.buzzer_sound = sound;
                }
                Task::none()
            }
            Message::TestBuzzer => {
                if let Some(edited) = self.edited_settings.as_ref() {
                    self.sound.test_buzzer(edited.sound.buzzer_sound);
                }
                Task::none()
            }
            Message::RequestRemoteId => {
                let task =
                    if let AppState::EditGameConfig(ConfigPage::Remotes(_, ref mut listening)) =
                        self.app_state
                    {
                        *listening = true;
                        Task::future(self.sound.request_next_remote_id()).map(|maybe_id| {
                            if let Some(id) = maybe_id {
                                Message::GotRemoteId(id)
                            } else {
                                Message::NoAction
                            }
                        })
                    } else {
                        unreachable!()
                    };
                trace!("AppState changed to {:?}", self.app_state);
                task
            }
            Message::GotRemoteId(id) => {
                let remotes = self
                    .edited_settings
                    .as_mut()
                    .map(|settings| &mut settings.sound.remotes);
                take_remote_id(&mut self.app_state, &mut self.last_app_state, remotes, id);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::DeleteRemote(index) => {
                if let Some(ref mut settings) = self.edited_settings {
                    settings.sound.remotes.remove(index);
                    if let AppState::EditGameConfig(ConfigPage::Remotes(ref mut position, _)) =
                        self.app_state
                    {
                        *position = remotes_window_start(*position, settings.sound.remotes.len());
                    }
                } else {
                    unreachable!()
                }
                Task::none()
            }
            Message::ConfirmationSelected(selection) => {
                // The site-locked refusal carries the page it was raised from
                // and offers one button, which returns the operator there with
                // their edit still staged — nothing was committed and nothing
                // is discarded.
                if let AppState::ConfirmationPage(ConfirmationKind::SiteLockedByGame(page)) =
                    self.app_state
                {
                    self.app_state = AppState::EditGameConfig(page);
                    trace!("AppState changed to {:?}", self.app_state);
                    return Task::none();
                }

                // The restart refusal works the same way: one OK button, which
                // returns the operator to the page it was raised from. Nothing
                // was changed, so there is nothing to undo. The Updates page can
                // be reached at startup without opening settings, so with no
                // staged settings there is no page to return to: go to the page the
                // app opens on.
                if let AppState::ConfirmationPage(ConfirmationKind::RestartLockedByGame(page)) =
                    self.app_state
                {
                    self.app_state = settings_page_or_home(
                        page,
                        self.edited_settings.is_some(),
                        self.config.mode,
                    );
                    trace!("AppState changed to {:?}", self.app_state);
                    return Task::none();
                }

                // The results-waiting warning: go back with the edit still
                // staged, look at the waiting results, or discard them and
                // carry out the switch that was asked for.
                if let AppState::ConfirmationPage(ConfirmationKind::ResultsWaiting(pending)) =
                    self.app_state
                {
                    return self.results_waiting_selected(pending, selection);
                }

                // The link refusal carries no page: the ACCESS TOKEN row exists
                // only on the Game config page, so that is where it returns.
                if matches!(
                    self.app_state,
                    AppState::ConfirmationPage(ConfirmationKind::LinkLockedByGame)
                ) {
                    self.app_state = AppState::EditGameConfig(ConfigPage::Game);
                    trace!("AppState changed to {:?}", self.app_state);
                    return Task::none();
                }

                // The source-switch confirmation is its own two-option page and
                // is deliberately not routed through `apply_game_confirmation`,
                // whose options all mean something about a game config this page
                // never touches. Both buttons land back on the Game page, where
                // the source buttons are.
                if let AppState::ConfirmationPage(ConfirmationKind::SourceSwitchClearsSelection(
                    target,
                )) = self.app_state
                {
                    return match selection {
                        ConfirmationOption::SwitchSource => {
                            // The clock kept running while this page was up, and
                            // the between-games clock starts the next game by
                            // itself when it expires — so the check made when the
                            // button was tapped may now be stale. Re-take it here
                            // or a switch confirmed seconds earlier repoints the
                            // results client and resets the clock underneath a
                            // game that has since started. `switch_to_source`
                            // documents BetweenGames as a precondition, and
                            // `reset_to_manual_break` does not set the period, so
                            // it would leave the running period with a
                            // break-length clock.
                            //
                            // Results that arrived while this page was up get
                            // the results-waiting warning, as the tap would.
                            let game_in_progress =
                                self.tm.lock().current_period() != GamePeriod::BetweenGames;
                            let results_queued = self.portal_manager.has_queued_items();
                            match source_tap_outcome(game_in_progress, results_queued, false) {
                                SourceTapOutcome::RefusedByGame => {
                                    self.app_state = AppState::ConfirmationPage(
                                        ConfirmationKind::SiteLockedByGame(ConfigPage::Game),
                                    );
                                    trace!("AppState changed to {:?}", self.app_state);
                                    Task::none()
                                }
                                SourceTapOutcome::WarnResultsWaiting => {
                                    self.app_state = AppState::ConfirmationPage(
                                        ConfirmationKind::ResultsWaiting(PendingSwitch::Tap(
                                            target,
                                        )),
                                    );
                                    trace!("AppState changed to {:?}", self.app_state);
                                    Task::none()
                                }
                                SourceTapOutcome::Confirm | SourceTapOutcome::SwitchNow => {
                                    self.app_state = AppState::EditGameConfig(ConfigPage::Game);
                                    trace!("AppState changed to {:?}", self.app_state);
                                    self.switch_to_source(target)
                                }
                            }
                        }
                        // Cancel. Nothing was committed, so there is nothing to
                        // put back — source, link, clock and client are all
                        // untouched.
                        _ => {
                            self.app_state = AppState::EditGameConfig(ConfigPage::Game);
                            trace!("AppState changed to {:?}", self.app_state);
                            Task::none()
                        }
                    };
                }

                // The restart confirmation is its own two-option page, raised from
                // Game info rather than from settings, so it is handled here and
                // never reaches `apply_game_confirmation`, whose options all mean
                // something about an edited game config. GO BACK returns to Game
                // info with nothing changed.
                if matches!(
                    self.app_state,
                    AppState::ConfirmationPage(ConfirmationKind::RestartGame)
                ) {
                    return match selection {
                        ConfirmationOption::GoBack => {
                            self.app_state = AppState::GameDetailsPage(false);
                            trace!("AppState changed to {:?}", self.app_state);
                            Task::none()
                        }
                        ConfirmationOption::RestartGame => self.restart_current_game(),
                        ConfirmationOption::DiscardChanges
                        | ConfirmationOption::EndGameAndApply
                        | ConfirmationOption::KeepGameAndApply
                        | ConfirmationOption::RestartAndApply
                        | ConfirmationOption::SwitchSource
                        | ConfirmationOption::SeeQueuedResults
                        | ConfirmationOption::SwitchAnyway => {
                            unreachable!("The RestartGame page offers only GoBack and RestartGame.")
                        }
                    };
                }

                if matches!(
                    self.app_state,
                    AppState::ConfirmationPage(
                        ConfirmationKind::GameConfigChangedFromApply(_)
                            | ConfirmationKind::GameNumberChangedFromApply
                            | ConfirmationKind::UwhPortalIncompleteFromApply
                            | ConfirmationKind::PortalTenantSwitch { .. }
                            | ConfirmationKind::SwitchToManualFromApply
                    )
                ) {
                    return self.apply_game_confirmation(selection);
                }

                // After ADR 009 Task 13 retired the global apply path, only
                // `ConfirmationKind::Error` (which offers DiscardChanges) and
                // `ConfirmationKind::UwhPortalLinkFailed` /
                // `ConfirmationKind::UwhPortalKeyUnusable` (which offer GoBack)
                // reach this match. The Game-related and PortalTenantSwitch
                // confirmations are dispatched to apply_game_confirmation above.
                self.app_state = match selection {
                    ConfirmationOption::DiscardChanges => AppState::MainPage,
                    ConfirmationOption::GoBack => AppState::KeypadPage(
                        KeypadPage::PortalLogin(
                            // why this cannot panic: this branch only runs after a
                            // portal link attempt, which requires a successfully
                            // constructed client; the guard is held only for `id()`.
                            self.uwhportal_client.as_ref().unwrap().lock().unwrap().id(),
                            false,
                        ),
                        0,
                    ),
                    ConfirmationOption::EndGameAndApply | ConfirmationOption::KeepGameAndApply => {
                        unreachable!(
                            "EndGameAndApply / KeepGameAndApply are only offered by *FromApply \
                             ConfirmationKind variants, which are dispatched above to \
                             apply_game_confirmation."
                        )
                    }
                    ConfirmationOption::RestartAndApply => {
                        unreachable!(
                            "RestartAndApply is only offered by PortalTenantSwitch pages, \
                             which are dispatched above to apply_game_confirmation."
                        )
                    }
                    ConfirmationOption::SwitchSource => {
                        unreachable!(
                            "SwitchSource is only offered by the SourceSwitchClearsSelection \
                             page, which is dispatched above."
                        )
                    }
                    ConfirmationOption::RestartGame => {
                        unreachable!(
                            "RestartGame is only offered by the RestartGame page, which is \
                             dispatched above."
                        )
                    }
                    ConfirmationOption::SeeQueuedResults | ConfirmationOption::SwitchAnyway => {
                        unreachable!(
                            "SeeQueuedResults / SwitchAnyway are only offered by the \
                             ResultsWaiting page, which is dispatched above."
                        )
                    }
                };
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::ConfirmScores(update) => {
                // A ConfirmScores tick queued before a mid-game restart can arrive
                // after it. `apply_tick` drops such a tick, but this handler would
                // still raise a score page (showing 0-0) for a game that was
                // abandoned, or end a confirm pause the restart already cleared and
                // start the break clock. Test it here with the same rule
                // `apply_tick` uses. Not "the engine is between games": a genuine
                // tick whose pause the updater already ended has the engine between
                // games too, and must still raise the page -- but the app's stored
                // snapshot is then still in play, so it is never stale.
                let stale = snapshot_transition(
                    &self.snapshot,
                    &update.snapshot,
                    update.caught_up,
                    self.tm.lock().current_period(),
                ) == SnapshotTransition::Stale;
                let mut task = Task::none();
                if self.config.confirm_score {
                    // Still handed to `apply_tick`, which drops it with a warning.
                    task = self.apply_tick(update.snapshot, update.caught_up);
                    if stale {
                        return task;
                    }
                    self.app_state = AppState::ConfirmScores;
                    trace!("AppState changed to {:?}", self.app_state);
                } else if stale {
                    warn!("Dropping a stale score-confirmation tick for a restarted game");
                } else {
                    if update.caught_up.is_some() {
                        // Should be unreachable: `observe_time_jump` refuses to act
                        // while a score-confirmation pause is up, and a placement always
                        // leaves time on the clock. Reported rather than dropped in
                        // silence, because this arm never reaches `apply_tick`, so a
                        // catch-up arriving here would otherwise leave no trace at all.
                        warn!(
                            "A sleep catch-up arrived on the same tick as a game end; \
                             the next-game refresh it should have triggered was skipped"
                        );
                    }
                    let mut tm = self.tm.lock();
                    let now = Instant::now();
                    if let Err(e) = tm.end_confirm_pause(now) {
                        // See `Message::ConfirmFinalScore`: the updater can have ended this
                        // pause already, leaving the page up. Not a crash.
                        debug!("Confirm pause had already ended: {e}");
                    }
                    tm.start_clock(now);
                    tm.update(now + Duration::from_millis(2)).unwrap(); // Need to update after game ends
                    if period_end_shows_main_page(update.snapshot.current_period) {
                        self.app_state = AppState::MainPage;
                    }
                    trace!("AppState changed to {:?}", self.app_state);
                }
                task
            }
            Message::ConfirmFinalScore { tie } => {
                let mut tm = self.tm.lock();
                let now = Instant::now();
                let scores = tm.get_scores();
                if !confirm_tap_matches(tie, scores) {
                    info!(
                        "Ignoring a score confirmation: the button was drawn for {}, and the \
                         score is now {scores}",
                        if tie { "a tie" } else { "a decided game" }
                    );
                    return Task::none();
                }
                info!("Manual Score confirmation");
                if let Err(e) = tm.end_confirm_pause(now) {
                    // The background updater can end this pause first. If its tick
                    // ended the pause but then failed to build a snapshot, the
                    // message that would have closed this page was lost with the
                    // error, so the page is still up while the engine has moved on.
                    // Acting on a pause that is already over gives the operator the
                    // outcome they asked for, so carry on rather than crash.
                    debug!("Confirm pause had already ended: {e}");
                }
                let snapshot = tm.generate_snapshot(now);
                std::mem::drop(tm);
                let task = match snapshot {
                    Some(snapshot) => self.apply_snapshot(snapshot),
                    None => {
                        // Only when the pause was already over and the break's clock has run
                        // out since. The next tick brings the app up to date.
                        warn!("No snapshot after confirming the score; waiting for the next tick");
                        Task::none()
                    }
                };
                self.app_state = AppState::MainPage;
                trace!("AppState changed to {:?}", self.app_state);
                task
            }
            Message::AutoConfirmScores(update) => {
                info!("Autoconfirming");

                // Same queued-before-restart case as `Message::ConfirmScores`, same
                // rule: a stale tick must not pull the operator off whatever page
                // they are on for a game that was abandoned.
                let stale = snapshot_transition(
                    &self.snapshot,
                    &update.snapshot,
                    update.caught_up,
                    self.tm.lock().current_period(),
                ) == SnapshotTransition::Stale;

                let task = self.apply_tick(update.snapshot, update.caught_up);
                if stale {
                    return task;
                }

                self.app_state = AppState::MainPage;

                trace!("AppState changed to {:?}", self.app_state);
                task
            }
            Message::TeamTimeout(color, switch) => {
                let mut tm = self.tm.lock();
                let now = Instant::now();
                if switch {
                    tm.switch_to_team_timeout(color).unwrap();
                } else {
                    tm.start_team_timeout(color, now).unwrap();
                }
                if let AppState::TimeEdit(_, _, ref mut time) = self.app_state {
                    *time = Some(tm.timeout_clock_time(now).unwrap());
                }
                let snapshot = tm.generate_snapshot(now).unwrap();
                std::mem::drop(tm);
                self.apply_snapshot(snapshot)
            }
            Message::RefTimeout(switch) => {
                let mut tm = self.tm.lock();
                let now = Instant::now();
                if switch {
                    tm.switch_to_ref_timeout(now).unwrap();
                } else {
                    tm.start_ref_timeout(now).unwrap();
                }
                if let AppState::TimeEdit(_, _, ref mut time) = self.app_state {
                    *time = Some(tm.timeout_clock_time(now).unwrap());
                }
                let snapshot = tm.generate_snapshot(now).unwrap();
                std::mem::drop(tm);
                self.apply_snapshot(snapshot)
            }
            Message::PenaltyShot(switch) => {
                let mut tm = self.tm.lock();
                let now = Instant::now();
                if switch {
                    if self.config.mode == Mode::Rugby {
                        tm.switch_to_rugby_penalty_shot(now).unwrap();
                    } else {
                        tm.switch_to_penalty_shot().unwrap();
                    }
                } else if self.config.mode == Mode::Rugby {
                    tm.start_rugby_penalty_shot(now).unwrap();
                } else {
                    tm.start_penalty_shot(now).unwrap();
                }
                if let AppState::TimeEdit(_, _, ref mut time) = self.app_state {
                    *time = Some(tm.timeout_clock_time(now).unwrap());
                }
                let snapshot = tm.generate_snapshot(now).unwrap();
                std::mem::drop(tm);
                self.apply_snapshot(snapshot)
            }
            Message::EndTimeout => {
                let mut tm = self.tm.lock();
                let now = Instant::now();
                let opens =
                    end_timeout_opens_confirm_page(&tm, self.config.confirm_score, now).unwrap();
                if opens {
                    // Arm the confirm pause so the confirm screen (below) can finish the period
                    // cleanly; a bare halt would leave `end_confirm_pause` with no pause to end,
                    // panicking on confirm (R6).
                    tm.end_game_ending_timeout(now).unwrap();
                } else {
                    // The timeout can run out between the screen being drawn and the tap
                    // landing. There is nothing left to end then.
                    if let Err(e) = tm.end_timeout(now) {
                        warn!("Ignoring END TIMEOUT: {e}");
                        return Task::none();
                    }
                    tm.update(now).unwrap();
                    // Ending a timeout can start the game clock: any game applied under
                    // the timeout (a REFRESH revive, a Settings pick, or the restore after
                    // a relaunch) starts its break the moment the timeout ends (PO rulings
                    // 2026-11-02 and 2026-11-03). TIME EDIT holds every clock still while it is open, and
                    // its APPLY refuses to set a running clock, so hold the break here and
                    // let CANCEL or APPLY resume it. Keyed on the game clock itself, not on
                    // why it started.
                    if let AppState::TimeEdit(ref mut was_running, ref mut game_time, _) =
                        self.app_state
                    {
                        if tm.game_clock_running() {
                            // Cannot fail: no timeout is set any more, so this stops the
                            // game clock just checked to be running at this same `now`.
                            tm.stop_clock(now).unwrap();
                            // Safety: the clock was stopped at `now` above, so it holds a
                            // time (the same unwrap `Message::EditTime` makes).
                            let held = tm.game_clock_time(now).unwrap();
                            // A break time the operator has already typed on this page
                            // stands: their TIME EDIT wins over the held break, as it
                            // does in the engine (`set_game_clock_time`).
                            if *game_time == self.time_edit_old.0 {
                                *game_time = held;
                            }
                            self.time_edit_old.0 = held;
                            *was_running = true;
                        }
                    }
                }
                let snapshot = tm.generate_snapshot(now).unwrap();
                std::mem::drop(tm);
                let task = self.apply_snapshot(snapshot);

                if opens {
                    self.app_state = AppState::ConfirmScores;
                    trace!("AppState changed to {:?}", self.app_state);
                }

                if let AppState::TimeEdit(_, _, ref mut timeout) = self.app_state {
                    *timeout = None;
                }
                trace!("AppState changed to {:?}", self.app_state);
                task
            }
            Message::CancelTimeout => {
                let mut tm = self.tm.lock();
                let now = Instant::now();
                // The Cancel button is only rendered for an active team timeout
                // inside its grace window, but a second tap, or the timeout ending
                // between the screen being drawn and the tap landing, still reaches
                // here with no timeout left to cancel. There is nothing to undo then.
                // Unlike EndTimeout, no `timeout_end_would_end_game` check is needed:
                // a team timeout only happens mid-half with the game clock stopped, so
                // cancelling it can never end the game — it just resumes play.
                if let Err(e) = tm.cancel_team_timeout(now) {
                    warn!("Ignoring CANCEL TIMEOUT: {e}");
                    return Task::none();
                }
                tm.update(now).unwrap();
                let snapshot = tm.generate_snapshot(now).unwrap();
                std::mem::drop(tm);
                let task = self.apply_snapshot(snapshot);
                // Cancelled from inside TIME EDIT: the timeout is gone, so the page must
                // stop holding a timeout value, as `EndTimeout` does. Otherwise APPLY
                // sets a timeout clock the engine no longer has.
                if let AppState::TimeEdit(_, _, ref mut timeout) = self.app_state {
                    *timeout = None;
                }
                task
            }
            Message::EventListFailed { unreachable } => {
                self.event_list_retry.failed(Instant::now());
                if unreachable {
                    self.events.portal_unreachable();
                    return Task::none();
                }
                let source = self.active_source();
                let was_awaited = self.events.awaiting_list(source);
                self.events.portal_refused();
                // The list already held is back in use, so what waited for it goes ahead, as
                // in `RecvEventList`.
                if was_awaited && !self.events.awaiting_list(source) {
                    self.site_answered();
                    self.refresh_shown_token()
                } else {
                    Task::none()
                }
            }
            Message::EventFetchFailed {
                event,
                fetch,
                unreachable,
                issued_at,
            } => {
                // Before the currency check: a REFRESH ends here when it brings no
                // schedule, whichever site that was.
                if fetch == EventFetch::Schedule {
                    if let AppState::GameDetailsPage(ref mut is_refreshing) = self.app_state {
                        *is_refreshing = false;
                    }
                }
                if reply_is_current(issued_at, self.site_generation) {
                    if fetch == EventFetch::Schedule {
                        self.events.schedule_unreachable(&event, unreachable);
                    }
                    if unreachable {
                        let now = Instant::now();
                        self.event_fetch_retries.unreachable(event, fetch, now);
                        // One lost connection, so EVENT and the token wait with it.
                        if self.reply_source() == GameSource::Portal {
                            self.events.portal_unreachable();
                            self.event_list_retry.failed(now);
                        }
                    }
                }
                Task::none()
            }
            Message::RecvEventList(e_list) => {
                self.event_list_retry.issued();
                let mut tasks = vec![];
                let e_map: BTreeMap<_, _> = e_list.into_iter().map(|e| (e.id.clone(), e)).collect();
                // Teams are NOT fetched here any more. This handler used to fire
                // one teams request per event, which was affordable only while
                // the list itself was fetched solely on opting in; now that the
                // list loads whatever the source, it would mean dozens of
                // requests for events nobody opens. They are fetched for the
                // event the operator picks instead — see
                // `ParameterSelected::Event` — which is the deferral ADR 017
                // parked in its Q2.
                let source = self.active_source();
                let was_awaited = self.events.awaiting_list(source);
                let staged = self
                    .edited_settings
                    .as_ref()
                    .and_then(|edited| edited.current_event_id.as_ref());
                self.events
                    .set_portal_list(e_map, &[self.current_event_id.as_ref(), staged]);
                // The token check of an open Settings page has been waiting for this.
                if was_awaited {
                    self.site_answered();
                    tasks.push(self.refresh_shown_token());
                }
                // Startup link restore: now that the event list is populated,
                // fetch the schedule for the restored event so RecvSchedule can
                // re-select the remembered game and start its scheduled countdown.
                if let Some(event_id) = self.pending_restore_schedule.take() {
                    let in_list = self.events.owns(GameSource::Portal, Some(&event_id));
                    if in_list {
                        tasks.push(self.request_teams_list(event_id.clone()));
                        tasks.push(self.request_schedule(event_id));
                    } else {
                        warn!(
                            "Restore event {} not in fetched event list; not re-linking schedule",
                            event_id.full()
                        );
                    }
                }
                Task::batch(tasks)
            }
            Message::RecvTeamsList(event_id, teams, issued_at) => {
                if !reply_is_current(issued_at, self.site_generation) {
                    warn!(
                        "Discarding the teams list for event {}: it was fetched from \
                         site generation {}, and the refbox is now on {}",
                        event_id.full(),
                        issued_at,
                        self.site_generation
                    );
                    return Task::none();
                }
                // Resolves against the COMMITTED source, not the staged one:
                // staging alone never moves the client, so a reply arriving
                // after a merely staged source change still belongs to the
                // committed one.
                let source = self.reply_source();
                if let Some(event) = self.events.get_mut(source, &event_id) {
                    event.teams = Some(teams);
                } else if source == GameSource::Portal && !self.events.portal_list_loaded() {
                    error!(
                        "Received teams for event_id {}, but there is no event list yet",
                        event_id.full()
                    );
                } else {
                    error!(
                        "Received teams for event_id {}, it is not in the event list",
                        event_id.full()
                    );
                }
                Task::none()
            }
            Message::RecvTeamRoster(team_id, numbers, issued_at) => {
                // Roster fetches go out in a batch, one per team in the
                // schedule, so a switch made while they are in flight would
                // otherwise let the departed site's replies refill the cache
                // `switch_to_source` has just cleared. `RecvSchedule` skips
                // re-fetching any team it already holds, the next game's two
                // aside, so such an entry would then shadow the new site's
                // numbers until its team's next game.
                if reply_is_current(issued_at, self.site_generation) {
                    self.team_rosters.insert(team_id, numbers);
                } else {
                    warn!(
                        "Discarding the roster for team {}: it was fetched from site \
                         generation {}, and the refbox is now on {}",
                        team_id.full(),
                        issued_at,
                        self.site_generation
                    );
                }
                Task::none()
            }
            Message::RecvSchedule(event_id, mut schedule, issued_at) => {
                // TIME EDIT holds every clock still, and this reply can revive a court
                // and start its break under the page, which the APPLY after it then
                // crashed on. Hold it until the page closes. Held only after the
                // currency check, so a stale reply never replaces a current one already
                // held; the replay still runs every check below as if it had just arrived.
                match schedule_reply_action(
                    matches!(self.app_state, AppState::TimeEdit(..)),
                    issued_at,
                    self.site_generation,
                ) {
                    ScheduleReplyAction::Discard => {
                        warn!(
                            "Discarding the schedule for event {}: it was fetched from \
                             site generation {}, and the refbox is now on {}",
                            event_id.full(),
                            issued_at,
                            self.site_generation
                        );
                        return Task::none();
                    }
                    ScheduleReplyAction::Hold => {
                        if self.held_schedule.is_some() {
                            info!(
                                "Holding the schedule for event {} until TIME EDIT closes; \
                                 it replaces a schedule already held",
                                event_id.full()
                            );
                        } else {
                            info!(
                                "Holding the schedule for event {} until TIME EDIT closes",
                                event_id.full()
                            );
                        }
                        self.held_schedule = Some((event_id, schedule, issued_at));
                        return Task::none();
                    }
                    ScheduleReplyAction::Act => {}
                }
                // A manual REFRESH (RequestPortalRefresh) spins the Game Info
                // button until a schedule arrives. Clear it for every success
                // path here, not just the between-games branch below.
                if let AppState::GameDetailsPage(ref mut is_refreshing) = self.app_state {
                    *is_refreshing = false;
                }
                if let Some(id) = self.current_event_id.as_ref().or_else(|| {
                    self.edited_settings
                        .as_ref()
                        .and_then(|edits| edits.current_event_id.as_ref())
                }) {
                    if id.full() != event_id.full() {
                        warn!(
                            "Received event data, but for the wrong event_id: {}",
                            event_id.full()
                        )
                    }
                } else {
                    warn!("Received event data, but there is no current event_id");
                }

                schedule
                    .games
                    .sort_by(|_, v1, _, v2| v1.start_time.cmp(&v2.start_time));

                let mut tasks: Vec<Task<Message>> = Vec::new();
                let mut courts = BTreeSet::new();
                for game in schedule.games.values() {
                    if !courts.contains(&game.court) {
                        courts.insert(game.court.clone());
                    }
                }
                let courts: Vec<_> = courts.into_iter().collect();

                if let Some(ref mut edits) = self.edited_settings {
                    if edits.should_adopt_auto_court(&event_id, courts.len()) {
                        edits.current_court = Some(courts[0].clone());
                    }
                }

                // Resolves against the COMMITTED source, not the staged one:
                // staging alone never moves the client, so a reply arriving
                // after a merely staged source change still belongs to the
                // committed one.
                let source = self.reply_source();
                self.events.schedule_unreachable(&event_id, false);
                self.site_answered();
                if let Some(event) = self.events.get_mut(source, &event_id) {
                    event.courts = Some(courts);
                    event.schedule = Some(schedule.clone());
                    if let Some(ref mut edits) = self.edited_settings {
                        if let Some(ref id) = edits.current_event_id {
                            if *id == event_id {
                                edits.schedule = Some(schedule.clone());
                            }
                        }
                        if let Some(ref mut entry) = self.page_entry_snapshot {
                            entry.schedule_arrived(&event_id, &schedule);
                        }
                    }
                    if let Some(ref id) = self.current_event_id {
                        if *id == event_id {
                            self.schedule = Some(schedule.clone());
                            self.refresh_court_schedule();
                            self.schedule_arrived_in_settings = self.edited_settings.is_some();
                            if self.edited_settings.is_none() {
                                let mut tm = self.tm.lock();
                                if tm.current_period() == GamePeriod::BetweenGames {
                                    // The one-shot is consumed here, whatever the
                                    // outcome, so a restore applies exactly once.
                                    let restore_num = self.pending_restore_game.take();
                                    // Safety: `self.schedule` was assigned from `schedule` two lines above.
                                    let schedule = self.schedule.as_ref().unwrap();
                                    // A blank next-game number is the engine's
                                    // "this court is finished" state, where the
                                    // break clock is held stopped at 0:00. Noted
                                    // before anything changes it, so that leaving
                                    // that state goes through `revive_court` below,
                                    // which restarts the clock (or, under a
                                    // timeout, leaves that to the timeout's end).
                                    // Asked of the engine because it reads the
                                    // GAME clock: `clock_is_running` reports a
                                    // timeout's clock instead, which hid a parked
                                    // court under a running REF TIMEOUT
                                    // (2026-11-02).
                                    let leaving_finished_state = tm.court_is_parked();
                                    let decision = next_game_from_schedule(
                                        schedule,
                                        restore_num.as_ref(),
                                        tm.next_game_info().as_ref().map(|info| &info.number),
                                        self.next_game_picked_by_hand.as_ref(),
                                        self.last_played.as_ref().map(|game| Anchor {
                                            game,
                                            remembered_start: self.last_played_start,
                                        }),
                                        self.current_court.as_deref(),
                                        time::OffsetDateTime::now_utc(),
                                    );
                                    let found = match decision {
                                        NextGameFromSchedule::Game(ref number) => {
                                            schedule.get_game_and_timing(number)
                                        }
                                        NextGameFromSchedule::CourtFinished
                                        | NextGameFromSchedule::NothingScheduled
                                        | NextGameFromSchedule::NeedsPick
                                        | NextGameFromSchedule::Unknown => (None, None),
                                    };

                                    if let (Some(game), Some(timing)) = found {
                                        info!(
                                            "Setting upcoming game info from received schedule: {game:?}"
                                        );
                                        let now = Instant::now();
                                        let restoring =
                                            restore_num.is_some() || leaving_finished_state;
                                        let info = NextGameInfo {
                                            number: game.number.clone(),
                                            timing: Some(timing.clone()),
                                            start_time: Some(game.start_time),
                                        };
                                        // Only consulted when the court is revived.
                                        let mut revive_failed = false;
                                        let retimed = if leaving_finished_state {
                                            // Records the game and starts the
                                            // countdown to it, unless a timeout is on
                                            // screen: then the countdown waits for the
                                            // timeout to end (PO ruling 2026-11-02).
                                            if let Err(e) = tm.revive_court(info, now) {
                                                error!(
                                                    "Could not bring the finished court back to life: {e}"
                                                );
                                                revive_failed = true;
                                            }
                                            false
                                        } else if restoring {
                                            // The countdown is set from the start
                                            // below, so there is nothing to re-time.
                                            tm.set_next_game(info);
                                            false
                                        } else {
                                            // Re-times a running break when the
                                            // organiser has moved the next game's
                                            // start, or once the clock runs again
                                            // after a move that arrived while it was
                                            // stopped.
                                            tm.set_next_game_and_retime(info, now)
                                        };
                                        if restoring || retimed {
                                            let new_game_config = if leaving_finished_state {
                                                // A court coming back to life: its break
                                                // clock is held stopped at 0:00, which
                                                // idles the time updater, so without a
                                                // fresh countdown the table would stay
                                                // dashed, START NOW greyed and the clock
                                                // frozen. `revive_court` above started
                                                // it, or, under a timeout, left it for
                                                // the timeout's end. Either way it has
                                                // already applied the game's timing, so
                                                // the config is copied now.
                                                if revive_failed {
                                                    None
                                                } else {
                                                    Some(tm.config().clone())
                                                }
                                            } else if restoring {
                                                // Start the live countdown to the
                                                // scheduled start so a restored session
                                                // is ready to go (same path the normal
                                                // between-games transition uses).
                                                // why this cannot panic: BetweenGames was
                                                // just checked and next_game was just set.
                                                tm.apply_next_game_start(now).unwrap();
                                                Some(tm.config().clone())
                                            } else {
                                                // Re-timed: show the new countdown at
                                                // once rather than on the time updater's
                                                // next tick. No timing rule was applied,
                                                // so the config is left as it is.
                                                None
                                            };
                                            // The one snapshot tail both paths share.
                                            let snapshot = tm.generate_snapshot(now);
                                            std::mem::drop(tm);
                                            if let Some(new_game_config) = new_game_config {
                                                self.config.game = new_game_config;
                                            }
                                            if let Some(snapshot) = snapshot {
                                                tasks.push(self.apply_snapshot(snapshot));
                                            } else {
                                                warn!(
                                                    "Could not build a snapshot after setting the break from the schedule; the screen was not updated"
                                                );
                                            }
                                        }
                                    } else {
                                        match decision {
                                            // The one answer the schedule actually
                                            // asserts: this court is played out.
                                            // Recorded, which parks a running break.
                                            NextGameFromSchedule::CourtFinished => {
                                                tm.set_no_next_game();
                                            }
                                            // Nothing is known well enough to act
                                            // on. Leave the engine as it is and let
                                            // the operator pick; with the portal
                                            // linked, `next_game_number` already
                                            // refuses to invent one.
                                            //
                                            // `NothingScheduled` belongs here, not
                                            // above, which is what the enum's own doc
                                            // has always said: a court the schedule
                                            // does not mention at all has not been
                                            // played out, and saying so would park
                                            // the clock on an assertion the schedule
                                            // never made. Reaching it needs a court
                                            // to vanish from an event it was chosen
                                            // from — the note's court is restored
                                            // without being checked against a later
                                            // schedule — which Eric confirmed does
                                            // not happen in practice (2026-09-04).
                                            // Kept defensive rather than given a
                                            // state of its own for that reason.
                                            NextGameFromSchedule::NothingScheduled
                                            | NextGameFromSchedule::NeedsPick
                                            | NextGameFromSchedule::Unknown => {}
                                            NextGameFromSchedule::Game(_) => {}
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if source == GameSource::Portal && !self.events.portal_list_loaded() {
                    error!(
                        "Received schedule for event_id {}, but there is no event list yet",
                        event_id.full()
                    );
                } else {
                    error!(
                        "Received schedule for event_id {}, it is not in the event list",
                        event_id.full()
                    );
                }

                // Pre-load every team in the schedule while there is time and
                // network, so the grid is available from the first game of the
                // day and no game start depends on a live fetch. `RecvSchedule`
                // is not once-per-link: handle_game_end requests a fresh
                // schedule at the end of every portal-linked game, and REFRESH,
                // event selection and startup restore all trigger it too. Skip
                // teams already in the roster cache so a 40-team event does not
                // re-fire ~40 concurrent GETs at the end of every game, right
                // when that game's score/stats POST is being enqueued.
                //
                // The next game's two teams are the exception: they are asked for
                // again even when held, so a number corrected on the site by the end
                // of a game, or before a REFRESH, reaches the grid. Read here, after
                // the code above has settled which game is next, and only for the
                // linked event: another event's schedule can reuse the same game number.
                let next_game = if self.current_event_id.as_ref() == Some(&event_id) {
                    let tm = self.tm.lock();
                    tm.next_game_info().as_ref().map(|info| info.number.clone())
                } else {
                    None
                };
                for id in rosters_to_fetch(&schedule, &self.team_rosters, next_game.as_ref()) {
                    tasks.push(self.request_team_roster(id));
                }
                Task::batch(tasks)
            }
            Message::RecvPortalToken(token_response, issued_for_event, issued_at) => {
                if !reply_is_current(issued_at, self.site_generation) {
                    // The answer came from a site the refbox has left, so it is
                    // dropped whole, before anything reads it. Two things below
                    // depend on that: `set_token` would install the departed
                    // site's key on the client now pointing elsewhere, and the
                    // config slot is chosen from `current_site`, which is
                    // assigned in the same two lines of `repoint_client` that
                    // bump the generation — so a current generation is exactly
                    // what makes that choice correct.
                    //
                    // The failure arms are dropped too. A "login failed" page
                    // for a site the operator has walked away from is the same
                    // wrong-site attribution, thrown over the page they are on
                    // now. Returning here also leaves `app_state` untouched:
                    // the handler otherwise routes to the Game page, which
                    // would pull the operator out of wherever the switch took
                    // them.
                    //
                    // Silent by design — a log line and nothing on screen. The
                    // operator is already looking at the new site's true token
                    // state (`refresh_token_indicator` runs on the switch), and
                    // the cost of the drop is one re-login, not a wrong answer.
                    warn!(
                        "Discarding a login answer: it was issued against site \
                         generation {}, and the refbox is now on {}",
                        issued_at, self.site_generation
                    );
                    return Task::none();
                }
                let mut task = Task::none();
                // The screen this answer asks for. It is shown only if Settings is still
                // open (see `login_answer_landing` below); the work done to reach it (a good
                // key filed, saved and handed to the uploader) happens either way.
                let landing = match token_response {
                    PortalTokenResponse::Success(token) => {
                        // The site's reply is not trusted text. A custom site is
                        // somebody else's server, and a key carrying a character a
                        // header cannot hold used to take the refbox down on the
                        // next call. One decision point, not two: the client itself
                        // refuses the key, so there is no way for the check and the
                        // store to disagree and let a request go out with no
                        // credential attached. Refusing here also keeps the key out
                        // of the config file, so it cannot come back at the next
                        // launch.
                        let token = token.trim().to_string();
                        // Judged without touching the shared client: installing the key to test
                        // it would put one event's credential on the handle the background
                        // uploader uses for another's.
                        //
                        // Empty is refused separately because `check_access_key` accepts it -- it
                        // only rejects characters a header cannot carry. Filed, `""` would be
                        // reported as a successful login while every reader treated it as no key
                        // at all: fetches uncredentialed, uploads refused, and nothing said so.
                        let refused = if token.is_empty() {
                            warn!("The site returned an empty access key");
                            true
                        } else if let Some(why) = check_access_key(&token).err() {
                            warn!("The site returned an access key that cannot be sent: {why}");
                            true
                        } else {
                            false
                        };
                        if refused {
                            AppState::ConfirmationPage(ConfirmationKind::UwhPortalKeyUnusable)
                        } else {
                            info!("Portal token request succeeded");
                            // Save it against the exact site and event that
                            // issued it, never against whatever event happens
                            // to be selected now -- the operator may have
                            // switched events while the login was in flight,
                            // and a key filed under the wrong event is a key
                            // that cannot work.
                            if !file_login_key(
                                &mut self.config,
                                self.current_site.base_url.expose(),
                                &issued_for_event,
                                issued_at,
                                self.site_generation,
                                token,
                            ) {
                                // Unreachable in normal flow — the guard at the top of this
                                // handler has already returned. Logged rather than ignored so
                                // that if it ever does fire, the reason a login silently failed
                                // to stick is in the log rather than nowhere.
                                warn!("A login answer went stale before its key could be filed");
                            } else {
                                // Into the store the background uploader reads. It resolves a
                                // key per call, so a newly filed one has to reach it before the
                                // next queued result goes out.
                                self.publish_access_keys();
                                // Save immediately. The handler routes to the Game page, so a
                                // key filed only in memory is lost if the operator backs out
                                // without applying, or the machine loses power — and returning
                                // to that event would need a fresh code from the portal
                                // website, which is the whole thing this store exists to avoid.
                                self.persist_config();
                            }
                            if let Some(ref mut settings) = self.edited_settings {
                                // Only for the event this key was issued for. If the operator
                                // staged a different event while the login was in flight, nothing
                                // here has checked *that* event, and painting the row green over
                                // it is the same untruth the suppressed-fetch case avoids. Its
                                // own verdict, set when it was staged, is left standing.
                                if settings.current_event_id.as_ref() == Some(&issued_for_event) {
                                    settings.token_status = TokenStatus::Connected;
                                    // A check still out used the key this one replaces.
                                    self.token_check = self.token_check.wrapping_add(1);
                                }
                            }

                            // Tell the portal manager the token is healthy
                            // again: clears the token-known-problem flag and
                            // resets queue-item attempt counters so pending
                            // items resume retrying on the next background
                            // tick. Errors here are logged but not
                            // propagated — the in-memory state is already
                            // correct and the operator has no actionable
                            // recovery from an I/O failure at this point.
                            if let Err(e) = self.portal_manager.token_refreshed() {
                                error!("portal_manager.token_refreshed failed: {e}");
                            }

                            if let Some(event_id) = self
                                .edited_settings
                                .as_ref()
                                .and_then(|settings| settings.current_event_id.as_ref())
                                .or(self.current_event_id.as_ref())
                                .cloned()
                            {
                                info!("Requesting schedule for event_id: {}", event_id.full());
                                task = self.request_schedule(event_id)
                            }

                            // A successful re-login lands on the edit-config
                            // Game page (the portal parameters page), if
                            // Settings is still open when it arrives.
                            AppState::EditGameConfig(ConfigPage::Game)
                        }
                    }
                    r @ PortalTokenResponse::NoPendingLink
                    | r @ PortalTokenResponse::InvalidCode => {
                        warn!("Portal token request failed: {:?}", r);
                        AppState::ConfirmationPage(ConfirmationKind::UwhPortalLinkFailed(r))
                    }
                };
                // Every landing but the Game page is a login that brought no usable key.
                if !matches!(landing, AppState::EditGameConfig(_)) {
                    task = self.refresh_token_after_failed_login(&issued_for_event);
                }
                match login_answer_landing(landing, self.edited_settings.is_some()) {
                    Some(screen) => {
                        self.app_state = screen;
                        trace!("AppState changed to {:?}", self.app_state);
                    }
                    None => info!(
                        "Settings was closed before the login answer arrived; the screen is left as it is"
                    ),
                }
                task
            }
            Message::PortalLoginFailed(event_id, issued_at) => {
                if reply_is_current(issued_at, self.site_generation) {
                    self.refresh_token_after_failed_login(&event_id)
                } else {
                    Task::none()
                }
            }
            Message::RecvTokenStatus(event_id, status, check) => {
                if !reply_is_current(check, self.token_check) {
                    info!(
                        "Discarding the token verdict for event {}: a newer check, a login or \
                         a change of site has replaced it",
                        event_id.full()
                    );
                    return Task::none();
                }
                if let Some(ref mut settings) = self.edited_settings {
                    // Drop a stale reply for an event the operator has since
                    // switched away from, so a late "valid" for a previous
                    // event can't paint a false OK for the current one. The
                    // schedule and auto-court paths already guard on event id.
                    if settings.current_event_id.as_ref() == Some(&event_id) {
                        settings.token_status = status;
                        if status == TokenStatus::NoConnection {
                            let now = Instant::now();
                            if settings.source == GameSource::Portal {
                                // The event comes first here too: ask for the list until the
                                // portal answers, and only then check the key again.
                                self.events.portal_unreachable();
                                self.event_list_retry.failed(now);
                            } else {
                                self.token_recheck.failed(now);
                            }
                        } else {
                            self.site_answered();
                        }
                    }
                }
                Task::none()
            }
            Message::StartClock => {
                self.tm.lock().start_clock(Instant::now());
                Task::none()
            }
            Message::StopClock => {
                self.tm.lock().stop_clock(Instant::now()).unwrap();
                Task::none()
            }
            Message::TimeUpdaterStarted(tx) => {
                // The updater's end of this handshake was hardened; this end is the same
                // handshake and runs on the UI thread, where a crash kills the process
                // outright and no lock recovery can help. If the updater has already gone
                // away there is nothing to hand the game state to, and saying so beats
                // taking the app down.
                if tx.blocking_send(self.tm.clone()).is_err() {
                    error!(
                        "Clock updater went away before it could be given the game state; \
                         the game clock will not advance"
                    );
                }
                Task::none()
            }
            Message::AlarmPressed => {
                // Mouse press on the alarm button.
                // Uniform hold model: always schedule a delay; duration depends on game state.
                if !(self.config.sound.sound_enabled && self.config.sound.manual_alarm_enabled) {
                    return Task::none();
                }
                if self.mouse_alarm_held {
                    return Task::none();
                }
                let was_active = self.spacebar_held;
                self.mouse_alarm_held = true;
                if was_active {
                    return Task::none();
                }
                let hold_duration = self.manual_alarm_hold_duration();
                self.alarm_delay_token += 1;
                let token = self.alarm_delay_token;
                info!(
                    "Manual alarm delay started (mouse), duration={hold_duration:?}, token={token}"
                );
                Task::future(async move {
                    sleep(hold_duration).await;
                    Message::AlarmDelayElapsed(token)
                })
            }
            Message::AlarmReleased => {
                // Mouse release — stop alarm only when spacebar is also not held.
                if self.mouse_alarm_held {
                    self.mouse_alarm_held = false;
                    if !self.spacebar_held {
                        info!("Manual alarm released (mouse)");
                        self.sound.stop_manual_buzzer();
                    }
                }
                Task::none()
            }
            Message::SpacebarPressed => {
                // Keyboard press — spacebar_held guards against OS key-repeat.
                if !(self.config.sound.sound_enabled && self.config.sound.manual_alarm_enabled) {
                    return Task::none();
                }
                // Spec: spacebar has no effect on screens other than the main game screen.
                // The subscription captures spacebar globally; this gate enforces the spec
                // restriction in the handler so text inputs and other screens are unaffected.
                if !matches!(self.app_state, AppState::MainPage) {
                    return Task::none();
                }
                if self.spacebar_held {
                    return Task::none();
                }
                let was_active = self.mouse_alarm_held;
                self.spacebar_held = true;
                if was_active {
                    return Task::none();
                }
                let hold_duration = self.manual_alarm_hold_duration();
                self.alarm_delay_token += 1;
                let token = self.alarm_delay_token;
                info!(
                    "Manual alarm delay started (spacebar), duration={hold_duration:?}, token={token}"
                );
                Task::future(async move {
                    sleep(hold_duration).await;
                    Message::AlarmDelayElapsed(token)
                })
            }
            Message::SpacebarReleased => {
                // Keyboard release — stop alarm only when mouse is also not held.
                if self.spacebar_held {
                    self.spacebar_held = false;
                    if !self.mouse_alarm_held {
                        info!("Manual alarm released (spacebar)");
                        self.sound.stop_manual_buzzer();
                    }
                }
                Task::none()
            }
            Message::AlarmDelayElapsed(token) => {
                // Fires after the per-state hold delay (150ms in active play, 1s otherwise).
                // Only start the sound if the token still matches (no newer press has
                // superseded this one) and at least one input is still held.
                if token == self.alarm_delay_token && (self.mouse_alarm_held || self.spacebar_held)
                {
                    info!("Manual alarm started after delay, token={token}");
                    self.sound.start_manual_buzzer();
                }
                Task::none()
            }
            Message::TimeoutRevivePressed(color) => {
                // Press-down on a used-up (greyed) team timeout button: begin the
                // 3-second revive hold. The view only attaches this on an eligible button.
                if matches!(&self.timeout_revive, Some(h) if h.color == color) {
                    return Task::none();
                }
                self.timeout_revive_token += 1;
                let token = self.timeout_revive_token;
                self.timeout_revive = Some(ReviveHold {
                    color,
                    phase: RevivePhase::Reviving,
                    token,
                });
                info!("Timeout-revive hold started for {color}, token={token}");
                Task::future(async move {
                    sleep(TIMEOUT_REVIVE_HOLD_DURATION).await;
                    Message::TimeoutReviveHoldElapsed(token, color)
                })
            }
            Message::TimeoutReviveReleased(color) => {
                // Finger up, or pointer left the button. In Reviving this cancels
                // (nothing given back); in Restored it confirms the already-revived timeout.
                if matches!(&self.timeout_revive, Some(h) if h.color == color) {
                    self.timeout_revive = None;
                    info!("Timeout-revive hold released for {color}");
                }
                Task::none()
            }
            Message::TimeoutReviveHoldElapsed(token, color) => {
                // The 3-second revive hold elapsed. Only proceed if this is still the
                // current Reviving hold for this team.
                if !matches!(
                    &self.timeout_revive,
                    Some(h) if h.color == color
                        && h.token == token
                        && h.phase == RevivePhase::Reviving
                ) {
                    return Task::none();
                }
                let result = revive_at(&mut self.tm.lock(), color, Instant::now());
                let apply_task = match result {
                    ReviveResult::Refused => {
                        // State moved on during the hold (e.g. half ended); nothing to do.
                        self.timeout_revive = None;
                        return Task::none();
                    }
                    ReviveResult::Revived(Some(snapshot)) => self.apply_snapshot(*snapshot),
                    ReviveResult::Revived(None) => {
                        warn!(
                            "Revived a {color} team timeout in the gap after 0:00; \
                             the next clock tick redraws the screen"
                        );
                        Task::none()
                    }
                };
                // Enter the "restored, hold to keep showing" state. It has no timer:
                // it persists until the finger is lifted, and release confirms the restore.
                // The token is still bumped so any stray in-flight hold timer is ignored;
                // Restored itself never waits on it.
                self.timeout_revive_token += 1;
                let token = self.timeout_revive_token;
                self.timeout_revive = Some(ReviveHold {
                    color,
                    phase: RevivePhase::Restored,
                    token,
                });
                info!("Timeout revived for {color}; awaiting release to confirm, token={token}");
                apply_task
            }
            Message::BeepTestStart => {
                // Distinguish "fresh start" from "resume from pause" using
                // beep_test_has_run, not current_period. During the warm-up
                // (current_period == Level(0)), both the fresh state AND the
                // paused state have the same period, so keying off the period
                // would clobber the paused remaining time. The has_run flag
                // is the right signal: false → operator pressing START for
                // the first time (fresh-start the warmup countdown), true →
                // operator pressing RESUME (preserve clock_state).
                let was_run_already = self.beep_test_has_run;
                self.beep_test_has_run = true;
                if let Some(ref mut bt_tm) = self.beep_test_tm {
                    let now = Instant::now();
                    if was_run_already {
                        // Resume — start_clock preserves the Stopped
                        // clock_time (the paused remaining time).
                        bt_tm.start_clock(now);
                    } else if let Err(e) = bt_tm.start_beep_test_now(now) {
                        error!("Failed to start beep test: {e}");
                    }
                }
                Task::none()
            }
            Message::BeepTestStop => {
                if let Some(ref mut bt_tm) = self.beep_test_tm {
                    if let Err(e) = bt_tm.stop_clock(Instant::now()) {
                        error!("Failed to stop beep-test clock: {e}");
                    }
                }
                Task::none()
            }
            Message::BeepTestReset => {
                self.reset_beep_test_state(Instant::now());
                Task::none()
            }
            Message::BeepTestTick => {
                // Drives the cadence engine forward, ships the snapshot to the
                // LED panel, and triggers any whistles/buzzers at the same
                // boundaries the standalone beep-test would.
                let now = Instant::now();
                let (completed, new_snapshot) = match self.beep_test_tm {
                    Some(ref mut bt_tm) => {
                        if let Err(e) = bt_tm.update(now) {
                            error!("Beep-test engine update failed: {e}");
                        }
                        (bt_tm.take_completed(), bt_tm.generate_snapshot(now))
                    }
                    None => return Task::none(),
                };

                // The schedule ran off its end: return the page to idle so the
                // next group can start without the operator pressing RESET.
                if completed {
                    info!("Beep test complete — resetting to idle");
                    self.reset_beep_test_state(now);
                    return Task::none();
                }

                // generate_snapshot returns None when the clock time would be
                // negative; nothing to ship this tick. The next tick recovers.
                let Some(new_snapshot) = new_snapshot else {
                    return Task::none();
                };
                self.maybe_play_beep_test_sound(&new_snapshot);
                // The LED panel pipeline accepts the full GameSnapshot;
                // synthesize one from the beep-test snapshot the same way the
                // existing `BeepTestSnapshot -> GameSnapshotNoHeap` conversion
                // does (BetweenGames + lap_count as white score).
                let game_snap = GameSnapshot {
                    current_period: GamePeriod::BetweenGames,
                    secs_in_period: new_snapshot.secs_in_period,
                    scores: BlackWhiteBundle {
                        black: 0,
                        white: new_snapshot.lap_count,
                    },
                    ..Default::default()
                };
                if let Err(e) = self.update_sender.send_snapshot(
                    game_snap,
                    // Beep test has no sides control: lap count always on the left.
                    false,
                    self.config.hardware.brightness,
                ) {
                    // Channel-full or closed: the next tick re-sends a fresh
                    // snapshot, so dropping one is acceptable.
                    warn!("Failed to send beep-test snapshot to LED panel: {e:?}");
                }
                self.beep_test_snapshot = new_snapshot;
                Task::none()
            }
            Message::BeepTestCycleDisplayLayout => {
                // Session-only: advance the in-memory beep-test layout and push
                // it to the display. Never written to config (resets to Default
                // on the next boot).
                self.beep_test_display_layout = self.beep_test_display_layout.next();
                let effective = crate::sim_frame::effective_beep_layout(
                    self.has_led_panel,
                    self.beep_test_display_layout,
                );
                if let Err(e) = self.update_sender.set_layout(effective) {
                    warn!("Failed to push beep-test display layout: {e:?}");
                }
                Task::none()
            }
            Message::BeepTestOpenSettings => {
                // Seed `edited_settings.mode` with the current mode so the
                // App Mode cycle button on the Settings landing has a value
                // to read/mutate. Other sub-pages (Sound, Edit Levels,
                // Language) overwrite `edited_settings` on their own entry,
                // so this seeding is safe.
                let current_language =
                    Language::from_lang_id(&crate::LANGUAGE_LOADER.current_languages()[0]);
                let edited_settings = EditableSettings {
                    config: self.tm.lock().config().clone(),
                    game_number: if self.snapshot.current_period == GamePeriod::BetweenGames {
                        self.snapshot.next_game_number.clone()
                    } else {
                        self.snapshot.game_number.clone()
                    },
                    white_on_right: self.config.hardware.white_on_right,
                    brightness: self.config.hardware.brightness,
                    front_display_layout: self.config.front_display_layout,
                    source: self.source,
                    remembered_remote: self.config.remembered_remote,
                    custom_site: self.config.custom_site.clone(),
                    token_status: TokenStatus::Checking,
                    current_event_id: self.current_event_id.clone(),
                    current_court: self.current_court.clone(),
                    schedule: self.schedule.clone(),
                    sound: self.config.sound.clone(),
                    mode: self.config.mode,
                    hide_time: self.config.hide_time,
                    courts: self.config.courts_in_use(),
                    collect_scorer_cap_num: self.config.collect_scorer_cap_num,
                    track_fouls_and_warnings: self.config.track_fouls_and_warnings,
                    force_keypad_numbers: self.config.force_keypad_numbers,
                    show_behind_schedule_time: self.config.show_behind_schedule_time,
                    confirm_score: self.config.confirm_score,
                    audible_countdown: self.config.audible_countdown,
                    live_updates: self.config.live_updates,
                    pending_language: Some(current_language),
                    original_language: Some(current_language),
                    beep_test_levels: None,
                    selected_level: 0,
                };
                self.edited_settings = Some(edited_settings);
                self.app_state = AppState::BeepTestSettings(BeepTestConfigPage::Main);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::BeepTestCloseSettings => {
                // Discard any staged edits (including the seeded mode) and
                // return to the BeepTest main view.
                self.edited_settings = None;
                self.app_state = AppState::BeepTestPage;
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::BeepTestEditOpenLanguage => {
                // Seed `edited_settings` with current language fields so the
                // BeepTest Language picker can stage a selection. Other
                // fields are filled with defaults / current-state mirrors;
                // the sub-page only reads `pending_language` and
                // `original_language`, so the rest is inert.
                let current_language =
                    Language::from_lang_id(&crate::LANGUAGE_LOADER.current_languages()[0]);
                let edited_settings = EditableSettings {
                    config: self.tm.lock().config().clone(),
                    game_number: if self.snapshot.current_period == GamePeriod::BetweenGames {
                        self.snapshot.next_game_number.clone()
                    } else {
                        self.snapshot.game_number.clone()
                    },
                    white_on_right: self.config.hardware.white_on_right,
                    brightness: self.config.hardware.brightness,
                    front_display_layout: self.config.front_display_layout,
                    source: self.source,
                    remembered_remote: self.config.remembered_remote,
                    custom_site: self.config.custom_site.clone(),
                    token_status: TokenStatus::Checking,
                    current_event_id: self.current_event_id.clone(),
                    current_court: self.current_court.clone(),
                    schedule: self.schedule.clone(),
                    sound: self.config.sound.clone(),
                    mode: self.config.mode,
                    hide_time: self.config.hide_time,
                    courts: self.config.courts_in_use(),
                    collect_scorer_cap_num: self.config.collect_scorer_cap_num,
                    track_fouls_and_warnings: self.config.track_fouls_and_warnings,
                    force_keypad_numbers: self.config.force_keypad_numbers,
                    show_behind_schedule_time: self.config.show_behind_schedule_time,
                    confirm_score: self.config.confirm_score,
                    audible_countdown: self.config.audible_countdown,
                    live_updates: self.config.live_updates,
                    pending_language: Some(current_language),
                    original_language: Some(current_language),
                    beep_test_levels: None,
                    selected_level: 0,
                };
                self.edited_settings = Some(edited_settings);
                self.app_state = AppState::BeepTestSettings(BeepTestConfigPage::Language);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::BeepTestLanguageCancel => {
                self.app_state = AppState::BeepTestSettings(BeepTestConfigPage::Main);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::BeepTestLanguageApply => {
                // Commit the staged language. Mirrors
                // `LanguageSelectComplete { canceled: false }`: when the
                // font family changes, the app restarts; otherwise we
                // apply the new language to the running UI in place.
                let lang_opt = self
                    .edited_settings
                    .as_ref()
                    .and_then(|e| e.pending_language);
                let original = self
                    .edited_settings
                    .as_ref()
                    .and_then(|e| e.original_language)
                    .unwrap_or(Language::English);
                if let Some(lang) = lang_opt {
                    let needs_restart = original.ui_font() != lang.ui_font();
                    self.config.language = Some(lang);
                    if let Err(e) = confy::store(crate::APP_NAME, None, &self.config) {
                        error!("Failed to persist config: {e}");
                    }
                    if needs_restart {
                        // Kill every simulator child so they do not linger as
                        // orphans after the iced runtime closes its windows.
                        for mut child in self.sim_children.drain(..) {
                            let _ = child.kill();
                        }
                        // Mark the restart and let iced gracefully close its
                        // windows. `main()` will spawn a fresh copy of the
                        // exe after the iced runtime returns.
                        RESTART_PENDING.store(true, Ordering::Relaxed);
                        self.app_state = AppState::MainPage;
                        trace!("AppState changed to {:?}", self.app_state);
                        return iced::exit();
                    }
                    // Apply the new language to the running UI (same font family).
                    crate::request_language(&crate::LANGUAGE_LOADER, &[lang.as_lang_id()]);
                }
                self.app_state = AppState::BeepTestSettings(BeepTestConfigPage::Main);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::BeepTestEditOpenSound => {
                // Seed `edited_settings` with a clone of the current sound
                // settings so the existing `ToggleBoolParameter` /
                // `CycleParameter` handlers (which mutate
                // `edited_settings.sound`) can be reused unchanged. Other
                // fields are filled with defaults / current-state mirrors;
                // the sub-page only reads `sound`, so the rest is inert.
                let current_language =
                    Language::from_lang_id(&crate::LANGUAGE_LOADER.current_languages()[0]);
                let edited_settings = EditableSettings {
                    config: self.tm.lock().config().clone(),
                    game_number: if self.snapshot.current_period == GamePeriod::BetweenGames {
                        self.snapshot.next_game_number.clone()
                    } else {
                        self.snapshot.game_number.clone()
                    },
                    white_on_right: self.config.hardware.white_on_right,
                    brightness: self.config.hardware.brightness,
                    front_display_layout: self.config.front_display_layout,
                    source: self.source,
                    remembered_remote: self.config.remembered_remote,
                    custom_site: self.config.custom_site.clone(),
                    token_status: TokenStatus::Checking,
                    current_event_id: self.current_event_id.clone(),
                    current_court: self.current_court.clone(),
                    schedule: self.schedule.clone(),
                    sound: self.config.sound.clone(),
                    mode: self.config.mode,
                    hide_time: self.config.hide_time,
                    courts: self.config.courts_in_use(),
                    collect_scorer_cap_num: self.config.collect_scorer_cap_num,
                    track_fouls_and_warnings: self.config.track_fouls_and_warnings,
                    force_keypad_numbers: self.config.force_keypad_numbers,
                    show_behind_schedule_time: self.config.show_behind_schedule_time,
                    confirm_score: self.config.confirm_score,
                    audible_countdown: self.config.audible_countdown,
                    live_updates: self.config.live_updates,
                    pending_language: Some(current_language),
                    original_language: Some(current_language),
                    beep_test_levels: None,
                    selected_level: 0,
                };
                self.edited_settings = Some(edited_settings);
                self.app_state = AppState::BeepTestSettings(BeepTestConfigPage::Sound);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::BeepTestSoundSettingsSave => {
                // Commit staged sound edits to live config, push them to the
                // sound controller, and persist to disk — mirroring the
                // ConfigPage::Sound Apply path used by the hockey-mode Sound
                // sub-page.
                self.apply_sound_options();
                self.persist_config();
                self.app_state = AppState::BeepTestSettings(BeepTestConfigPage::Main);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::BeepTestSoundSettingsCancel => {
                self.app_state = AppState::BeepTestSettings(BeepTestConfigPage::Main);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::BeepTestEditOpenBuzzer => {
                // Navigate from the BeepTest Sound sub-page to the Buzzer
                // picker. `edited_settings` is already seeded by
                // `BeepTestEditOpenSound` — do NOT re-seed it here.
                self.app_state = AppState::BeepTestSettings(BeepTestConfigPage::Buzzer);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::BeepTestSelectBuzzer(sound) => {
                // Stage the tapped sound into edited_settings.
                if let Some(edited) = self.edited_settings.as_mut() {
                    edited.sound.buzzer_sound = sound;
                }
                Task::none()
            }
            Message::BeepTestTestBuzzer => {
                // Play the currently-staged buzzer sound without committing.
                if let Some(edited) = self.edited_settings.as_ref() {
                    self.sound.test_buzzer(edited.sound.buzzer_sound);
                }
                Task::none()
            }
            Message::BeepTestBuzzerSave => {
                // Return to Sound sub-page keeping the staged selection;
                // `BeepTestSoundSettingsSave` will persist it.
                self.app_state = AppState::BeepTestSettings(BeepTestConfigPage::Sound);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::BeepTestBuzzerCancel => {
                // Revert the staged sound to the live value, then return.
                if let Some(edited) = self.edited_settings.as_mut() {
                    edited.sound.buzzer_sound = self.config.sound.buzzer_sound;
                }
                self.app_state = AppState::BeepTestSettings(BeepTestConfigPage::Sound);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::BeepTestEditOpenLevels => {
                // Seed `edited_settings` with a clone of the live level list
                // and `selected_level = 0` so the Edit Levels page can mutate
                // the staged copy in isolation. Other fields are filled with
                // defaults / current-state mirrors mirroring
                // `BeepTestEditOpenSound`; the sub-page only reads
                // `beep_test_levels` and `selected_level`, so the rest is inert.
                let current_language =
                    Language::from_lang_id(&crate::LANGUAGE_LOADER.current_languages()[0]);
                let edited_settings = EditableSettings {
                    config: self.tm.lock().config().clone(),
                    game_number: if self.snapshot.current_period == GamePeriod::BetweenGames {
                        self.snapshot.next_game_number.clone()
                    } else {
                        self.snapshot.game_number.clone()
                    },
                    white_on_right: self.config.hardware.white_on_right,
                    brightness: self.config.hardware.brightness,
                    front_display_layout: self.config.front_display_layout,
                    source: self.source,
                    remembered_remote: self.config.remembered_remote,
                    custom_site: self.config.custom_site.clone(),
                    token_status: TokenStatus::Checking,
                    current_event_id: self.current_event_id.clone(),
                    current_court: self.current_court.clone(),
                    schedule: self.schedule.clone(),
                    sound: self.config.sound.clone(),
                    mode: self.config.mode,
                    hide_time: self.config.hide_time,
                    courts: self.config.courts_in_use(),
                    collect_scorer_cap_num: self.config.collect_scorer_cap_num,
                    track_fouls_and_warnings: self.config.track_fouls_and_warnings,
                    force_keypad_numbers: self.config.force_keypad_numbers,
                    show_behind_schedule_time: self.config.show_behind_schedule_time,
                    confirm_score: self.config.confirm_score,
                    audible_countdown: self.config.audible_countdown,
                    live_updates: self.config.live_updates,
                    pending_language: Some(current_language),
                    original_language: Some(current_language),
                    beep_test_levels: Some(self.config.beep_test.levels.clone()),
                    selected_level: 0,
                };
                self.edited_settings = Some(edited_settings);
                self.app_state = AppState::BeepTestSettings(BeepTestConfigPage::EditLevels);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::BeepTestEditSelectLevel(idx) => {
                if let Some(ref mut edited) = self.edited_settings {
                    if let Some(ref levels) = edited.beep_test_levels {
                        if idx < levels.len() {
                            edited.selected_level = idx;
                        }
                    }
                }
                Task::none()
            }
            Message::BeepTestEditCountInc => {
                if let Some(ref mut edited) = self.edited_settings {
                    let sel = edited.selected_level;
                    if let Some(ref mut levels) = edited.beep_test_levels {
                        if let Some(level) = levels.get_mut(sel) {
                            if level.count < MAX_LAPS_PER_LEVEL {
                                level.count = level.count.saturating_add(1);
                            }
                        }
                    }
                }
                Task::none()
            }
            Message::BeepTestEditCountDec => {
                if let Some(ref mut edited) = self.edited_settings {
                    let sel = edited.selected_level;
                    if let Some(ref mut levels) = edited.beep_test_levels {
                        if let Some(level) = levels.get_mut(sel) {
                            if level.count > 1 {
                                level.count -= 1;
                            }
                        }
                    }
                }
                Task::none()
            }
            Message::BeepTestEditDurationInc => {
                if let Some(ref mut edited) = self.edited_settings {
                    let sel = edited.selected_level;
                    if let Some(ref mut levels) = edited.beep_test_levels {
                        if let Some(level) = levels.get_mut(sel) {
                            level.duration = level
                                .duration
                                .saturating_add(std::time::Duration::from_secs(1));
                        }
                    }
                }
                Task::none()
            }
            Message::BeepTestEditDurationDec => {
                if let Some(ref mut edited) = self.edited_settings {
                    let sel = edited.selected_level;
                    if let Some(ref mut levels) = edited.beep_test_levels {
                        if let Some(level) = levels.get_mut(sel) {
                            if level.duration > std::time::Duration::from_secs(1) {
                                level.duration -= std::time::Duration::from_secs(1);
                            }
                        }
                    }
                }
                Task::none()
            }
            Message::BeepTestEditAddLevel => {
                if let Some(ref mut edited) = self.edited_settings {
                    if let Some(ref mut levels) = edited.beep_test_levels {
                        if levels.len() < MAX_LEVELS {
                            let new_level = levels
                                .get(edited.selected_level)
                                .cloned()
                                .unwrap_or_else(|| crate::config::Level {
                                    count: 4,
                                    duration: std::time::Duration::from_secs(20),
                                });
                            let insert_at = (edited.selected_level + 1).min(levels.len());
                            levels.insert(insert_at, new_level);
                            edited.selected_level = insert_at;
                        }
                    }
                }
                Task::none()
            }
            Message::BeepTestEditRemoveLevel => {
                if let Some(ref mut edited) = self.edited_settings {
                    let sel = edited.selected_level;
                    if let Some(ref mut levels) = edited.beep_test_levels {
                        if levels.len() > 1 && sel < levels.len() {
                            levels.remove(sel);
                            edited.selected_level = sel.saturating_sub(1);
                        }
                    }
                }
                Task::none()
            }
            Message::BeepTestEditSelectPreset(preset) => {
                // Replace the staged levels wholesale. This is a staged edit
                // like any other on this page — the Apply footer commits it and
                // Cancel discards it. Selection returns to the first level
                // because the previously-selected index may no longer exist.
                // preset.config() also returns `pre` (the warm-up), which is
                // discarded here: `pre` isn't operator-editable anywhere and is
                // 10 seconds for every preset, so only `levels` is staged.
                if let Some(ref mut edited) = self.edited_settings {
                    if edited.beep_test_levels.is_some() {
                        edited.beep_test_levels = Some(preset.config().levels);
                        edited.selected_level = 0;
                    }
                }
                Task::none()
            }
            Message::BeepTestEditLevelsSave => {
                if let Some(ref edited) = self.edited_settings {
                    if let Some(ref levels) = edited.beep_test_levels {
                        self.config.beep_test.levels = levels.clone();
                    }
                }
                self.persist_config();
                // The engine holds its own copy of the schedule — push the
                // edited one in, or the next run counts down the old times.
                let beep_test_config = self.config.beep_test.clone();
                let now = Instant::now();
                if let Some(ref mut bt_tm) = self.beep_test_tm {
                    bt_tm.set_config(beep_test_config, now);
                }
                // set_config() only resets the engine — bring the app-side
                // has_run/snapshot state back to idle too, so this stays
                // consistent if a future entry point (e.g. a court-length
                // preset) reaches set_config() while has_run is true.
                self.reset_beep_test_state(now);
                self.app_state = AppState::BeepTestSettings(BeepTestConfigPage::Main);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::BeepTestEditLevelsCancel => {
                self.app_state = AppState::BeepTestSettings(BeepTestConfigPage::Main);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::BeepTestRestartToApply => {
                // Commit the staged mode (cycled directly on the Settings
                // landing). When it differs from the current mode, follow
                // the same exec-restart sequence used by the hockey-mode
                // PortalTenantSwitch RestartAndApply arm: clear the linked
                // event (so the portal-health task stops probing the old
                // tenant), flush the portal retry queue (items queued
                // under the old tenant cannot be delivered to the new
                // one), persist the config to disk, kill simulator
                // children, mark the restart, and exit iced. `main()`
                // spawns a fresh copy of the exe after the runtime
                // returns, avoiding the brief overlap of old + new windows
                // that a synchronous `std::process::exit(0)` would produce.
                let new_mode = self
                    .edited_settings
                    .as_ref()
                    .map(|e| e.mode)
                    .unwrap_or(self.config.mode);
                self.edited_settings = None;
                if new_mode != self.config.mode {
                    self.config.mode = new_mode;
                    self.set_current_event_id(None);
                    // Portal only, for the reason given in the RestartAndApply
                    // arm: a custom site is the same address either side of a
                    // mode change, so its queued results stay deliverable.
                    if self.source == GameSource::Portal {
                        if let Err(e) = self.portal_manager.discard_all_queued() {
                            error!("Failed to flush portal queue before restart: {e}");
                        }
                    }
                    if let Err(e) = confy::store(APP_NAME, None, &self.config) {
                        error!("Failed to persist config before restart: {e}");
                    }
                    for mut child in self.sim_children.drain(..) {
                        let _ = child.kill();
                    }
                    RESTART_PENDING.store(true, Ordering::Relaxed);
                    self.app_state = AppState::MainPage;
                    trace!("AppState changed to {:?}", self.app_state);
                    return iced::exit();
                }
                self.app_state = AppState::BeepTestSettings(BeepTestConfigPage::Main);
                trace!("AppState changed to {:?}", self.app_state);
                Task::none()
            }
            Message::NoAction => Task::none(),
            // `update()` untags every message before it gets here, so a `Tap` is a
            // bug. Log it, then apply the same late-tap guard rather than crash.
            Message::Tap { screen, message } => {
                error!("A tagged tap reached handle_message: drawn on {screen:?}: {message:?}");
                match untag(
                    Message::Tap { screen, message },
                    screen_kind(&self.app_state),
                ) {
                    Some(inner) => self.handle_message(inner),
                    None => Task::none(),
                }
            }
        }
    }

    pub(super) fn view(&self) -> Element<'_, Message> {
        // During Game Config edit, the operator may have picked a new event whose
        // teams have already loaded into the EventStore but whose commit is still
        // pending Apply. Resolve teams against the in-edit event id AND the staged
        // source (when present) so the picker shows real team names during edit;
        // fall back to the committed event id and source outside of edit.
        let active_event_id = self
            .edited_settings
            .as_ref()
            .and_then(|edits| edits.current_event_id.as_ref())
            .or(self.current_event_id.as_ref());
        let (clock_running, sd_counts_down, (fouls_in_order, warnings_in_order)) = {
            let tm = self.tm.lock();
            (
                tm.clock_is_running(),
                tm.sd_counts_down(),
                // Sorting and copying every foul and warning is only worth it on the one
                // page that lists them this way.
                if matches!(self.app_state, AppState::WarningsSummaryPage { .. }) {
                    (tm.fouls_in_entry_order(), tm.warnings_in_entry_order())
                } else {
                    (Vec::new(), Vec::new())
                },
            )
        };
        let data = ViewData {
            snapshot: &self.snapshot,
            mode: self.config.mode,
            source: self.source,
            // Both from the engine under one lock. `sd_counts_down` must come from the
            // engine's live config, never `self.config.game`, which lags a Portal
            // game's timing (adopted by the engine at kick-off) until APPLY.
            clock: GameClockFlags {
                running: clock_running,
                sd_counts_down,
            },
            teams: active_event_id.and_then(|id| {
                self.events
                    .get(self.active_source(), id)
                    .and_then(|event| event.teams.as_ref())
            }),
            // On a remote source the portal health indicator is dormant
            // whenever Using-UWH-Portal is off OR no event is linked: `Some`
            // only when the feature is on AND an event is linked; otherwise
            // `None` and the time banner falls back to the pre-feature layout.
            // See ADR 011 amendments 2026-04-23 (event-linked gate) and
            // 2026-05-16 (using-uwh-portal gate).
            // On MANUAL the tile is `Some` while results are still waiting to be
            // sent, so the operator can reach the waiting-results page and
            // discard them; with nothing waiting it stays `None` (ruling
            // 2026-11-06). In Beep Test it is always `None`. See
            // `portal_tile_shown`.
            portal_indicator: if portal_tile_shown(
                self.config.mode,
                self.uses_remote(),
                self.current_event_id.is_some(),
                self.portal_manager.has_queued_items(),
            ) {
                let mut state = self.portal_manager.indicator_state();
                state.site_is_custom = if self.uses_remote() {
                    // The committed source, not the one staged in the editor:
                    // the tile reports the live connection, so choosing CUSTOM
                    // must not change the emblem until APPLY.
                    self.source == GameSource::Custom
                } else {
                    // MANUAL: show the site the waiting results are going to.
                    self.current_site.kind == SiteKind::Custom
                };
                Some(state)
            } else {
                None
            },
            has_led_panel: self.has_led_panel,
            committed_site_url: &self.config.custom_site.url,
            fouls_in_order,
            warnings_in_order,
        };

        let mut main_view = column![match self.app_state {
            AppState::MainPage => {
                let (game_config, next_game_block) = self.displayed_timing();
                let behind_schedule = self.current_behind_schedule();
                build_main_view(
                    data,
                    &game_config,
                    next_game_block,
                    self.uses_remote(),
                    self.schedule.as_ref(),
                    self.config.fouls_tracked(),
                    self.config.sound.sound_enabled && self.config.sound.manual_alarm_enabled,
                    self.mouse_alarm_held || self.spacebar_held,
                    behind_schedule,
                    self.delay_showing,
                    self.tm
                        .lock()
                        .last_game_info()
                        .map(|i| (i.game_number.clone(), i.scores)),
                )
            }
            AppState::TimeEdit(_, time, timeout_time) => build_time_edit_view(
                data,
                time,
                timeout_time,
                self.time_edit_old.0,
                self.time_edit_old.1,
            ),
            AppState::ScoreEdit { scores } =>
                build_score_edit_view(data, scores, self.snapshot.scores),
            AppState::PenaltyOverview(indices) => build_penalty_overview_page(
                data,
                self.pen_edit.get_printable_lists(Instant::now()).unwrap(),
                indices
            ),
            AppState::WarningOverview(indices) => build_warning_overview_page(
                data,
                self.warn_edit.get_printable_lists(Instant::now()).unwrap(),
                indices
            ),
            AppState::FoulOverview(indices) => build_foul_overview_page(
                data,
                self.foul_edit.get_printable_lists(Instant::now()).unwrap(),
                indices
            ),
            AppState::KeypadPage(page, player_num) => {
                let rosters = self.picker_rosters();
                build_keypad_page(
                    data,
                    page,
                    player_num,
                    &self.config,
                    KeypadOriginals {
                        game: self
                            .edited_settings
                            .as_ref()
                            .map(|e| (e.game_number.clone(), e.courts)),
                        timeouts: self.edited_settings.as_ref().map(|e| {
                            (
                                e.config.team_timeout_duration,
                                e.config.timeouts_counted_per_half,
                                u32::from(e.config.num_team_timeouts_allowed),
                            )
                        }),
                        entry: self.entry_opened_with.as_ref(),
                    },
                    &rosters,
                )
            }
            AppState::GameDetailsPage(is_refreshing) => {
                let (game_config, next_game_block) = self.displayed_timing();
                build_game_info_page(
                    data,
                    &game_config,
                    next_game_block,
                    self.uses_remote(),
                    is_refreshing,
                    self.schedule.as_ref(),
                    self.tm
                        .lock()
                        .last_game_info()
                        .map(|i| (i.game_number.clone(), i.scores)),
                )
            }
            AppState::WarningsSummaryPage {
                foul_line,
                warning_line,
            } => build_warnings_summary_page(data, foul_line, warning_line),
            AppState::PowerPage => build_power_page(data),
            AppState::EditGameConfig(page) => {
                let edited = self.edited_settings.as_ref().unwrap();
                // On the pages whose DONE leaves Settings, DONE drops the edit
                // buffer, so it may show only while the page's edits equal the
                // live settings (see `page_matches_live`). The SITE editor's DONE
                // sends its APPLY instead and drops nothing; it may show only
                // while that site is already in use (see `custom_site_in_use`).
                // `live_editable_settings` locks `self.tm`; the only other guard in
                // this function is scoped to the `clock_running` block above and is
                // already dropped here.
                let done_allowed = match page {
                    ConfigPage::Game
                    | ConfigPage::App
                    | ConfigPage::Display
                    | ConfigPage::Sound => {
                        page_matches_live(
                            page,
                            edited,
                            self.live_editable_settings(TokenStatus::Checking),
                        )
                    }
                    // Language has no sub-page, so its entry snapshot (the language
                    // the app runs in) is never re-taken from unapplied edits.
                    ConfigPage::Language => true,
                    ConfigPage::CustomSite(_) => custom_site_in_use(
                        self.source,
                        self.current_event_id.as_ref(),
                        edited.current_event_id.as_ref(),
                        self.pending_site_change(page).is_some(),
                        &self.config.custom_site.url,
                        &edited.custom_site.url,
                    ),
                    _ => false,
                };
                build_game_config_edit_page(
                    data,
                    edited,
                    &self.events,
                    page,
                    self.page_entry_snapshot.as_ref(),
                    self.power_controls_visible(),
                    site_serves(self.current_site.kind, edited.source),
                    done_allowed,
                )
            }
            AppState::ParameterEditor(param, dur, single_half) => build_game_parameter_editor(
                data,
                param,
                dur,
                single_half,
                self.edited_settings
                    .as_ref()
                    .map_or(&self.config.game, |s| &s.config),
            ),
            AppState::SuddenDeathEditor(edit) => build_sudden_death_editor(
                data,
                edit,
                self.edited_settings
                    .as_ref()
                    .map_or(&self.config.game, |s| &s.config),
            ),
            AppState::CountdownEditor {
                show_countdown,
                audible_countdown,
            } => build_countdown_editor(
                data,
                show_countdown,
                audible_countdown,
                // why this cannot panic: see the countdown page's APPLY in
                // `ParameterEditComplete` -- this page is only ever shown while
                // `edited_settings` is populated.
                self.edited_settings.as_ref().unwrap(),
            ),
            AppState::ParameterList(param, index) => build_list_selector_page(
                data,
                param,
                index,
                self.edited_settings.as_ref().unwrap(),
                &self.events,
            ),
            AppState::ConfirmationPage(ref kind) => {
                build_confirmation_page(data, kind)
            }
            AppState::ConfirmScores => {
                // Read under one lock, so the scores, the button and the note always agree.
                let (scores, outcome, show_countdown, game_number) = {
                    let tm = self.tm.lock();
                    (
                        tm.get_scores(),
                        tm.confirm_outcome(),
                        tm.confirm_countdown_running(),
                        tm.game_number(),
                    )
                };
                build_score_confirmation_page(
                    data,
                    scores,
                    self.confirm_page_names(&game_number),
                    outcome,
                    show_countdown,
                )
            }
            AppState::PortalDetailPage { scroll_index } =>
                build_portal_detail_page(
                    data,
                    self.portal_manager.detail_rows(),
                    scroll_index,
                    !self.portal_manager.has_startup_problem(),
                ),
            AppState::PortalAttentionAction {
                ref item_id,
                discard_armed,
            } => {
                if let Some(item) = self.portal_manager.find(item_id) {
                    build_portal_attention_action(
                        data,
                        item_id.clone(),
                        item.id.game_number.clone(),
                        item.black_score,
                        item.white_score,
                        // Same test the row tap and Retry use, so the page's
                        // wording always matches what Retry will do.
                        self.portal_manager.is_stats_pending(item_id),
                        discard_armed,
                    )
                } else {
                    // Item was resolved or discarded while the operator
                    // was on this page. Fall back to the detail page so
                    // the operator sees the actual queue state.
                    build_portal_detail_page(
                        data,
                        self.portal_manager.detail_rows(),
                        0,
                        !self.portal_manager.has_startup_problem(),
                    )
                }
            }
            AppState::BeepTestPage => {
                // Invariant (Task 6 of beep-test absorption): `beep_test_tm`
                // is `Some` exactly when `config.mode == Mode::BeepTest`, and
                // `AppState::BeepTestPage` is only ever reached in that mode.
                // A panic here would indicate that invariant was violated —
                // a programming error, not a runtime condition.
                let bt_tm = self
                    .beep_test_tm
                    .as_ref()
                    .expect("beep_test_tm must be Some when AppState is BeepTestPage");
                build_beep_test_page(
                    &self.beep_test_snapshot,
                    &self.config.beep_test,
                    bt_tm.clock_is_running(),
                    self.beep_test_has_run,
                )
            }
            AppState::Updates {
                ref state,
                backup_available,
            } => make_updates_page(
                data,
                state,
                backup_available,
                self.pending_update.as_ref().map(|r| r.version),
                self.update_backup_version,
            ),
            AppState::BeepTestSettings(page) => match page {
                BeepTestConfigPage::Main => {
                    // App Mode is cycled directly on the landing. The
                    // staged mode lives in `edited_settings.mode` (seeded
                    // by `BeepTestOpenSettings`); a missing `edited_settings`
                    // here falls back to the current mode, which renders
                    // identically.
                    let staged_mode = self
                        .edited_settings
                        .as_ref()
                        .map(|e| e.mode)
                        .unwrap_or(self.config.mode);
                    build_beep_test_settings_landing(
                        &self.config,
                        staged_mode,
                        self.beep_test_has_run,
                        self.beep_test_display_layout,
                        self.has_led_panel,
                    )
                }
                BeepTestConfigPage::Sound => {
                    // Invariant (Task 5 of beep-test redesign):
                    // `BeepTestEditOpenSound` seeds `edited_settings` before
                    // navigating to the Sound sub-page, and every exit path
                    // (Save / Cancel) clears it on its way back to the
                    // landing. Reaching this arm with `edited_settings ==
                    // None` would indicate that invariant was violated —
                    // a programming error, not a runtime condition.
                    let edited = self.edited_settings.as_ref().expect(
                        "edited_settings must be Some when AppState is BeepTestSettings(Sound)",
                    );
                    build_beep_test_sound_settings_page(
                        &self.config,
                        &edited.sound,
                    )
                }
                BeepTestConfigPage::EditLevels => {
                    // Invariant (Task 6 of beep-test redesign):
                    // `BeepTestEditOpenLevels` seeds `edited_settings` with a
                    // staged `beep_test_levels` before navigating to this
                    // sub-page, and every exit path (Save / Cancel) clears
                    // `edited_settings` on its way back to the landing.
                    // Reaching this arm with `edited_settings == None` or
                    // `beep_test_levels == None` would indicate that invariant
                    // was violated — a programming error, not a runtime
                    // condition.
                    let edited = self.edited_settings.as_ref().expect(
                        "edited_settings must be Some when AppState is BeepTestSettings(EditLevels)",
                    );
                    let levels = edited.beep_test_levels.as_ref().expect(
                        "beep_test_levels must be Some when AppState is BeepTestSettings(EditLevels)",
                    );
                    build_beep_test_edit_levels_page(
                        &self.config,
                        levels,
                        edited.selected_level,
                    )
                }
                BeepTestConfigPage::Language => {
                    // Invariant: `BeepTestEditOpenLanguage` seeds
                    // `edited_settings` before navigating to the Language
                    // sub-page, and every exit path (Apply / Cancel) clears
                    // `edited_settings` on its way back to the landing.
                    // Reaching this arm with `edited_settings == None` would
                    // indicate that invariant was violated — a programming
                    // error, not a runtime condition.
                    let edited = self.edited_settings.as_ref().expect(
                        "edited_settings must be Some when AppState is BeepTestSettings(Language)",
                    );
                    build_beep_test_language_picker(
                        edited,
                    )
                }
                BeepTestConfigPage::Buzzer => {
                    // Invariant: `BeepTestEditOpenSound` seeds
                    // `edited_settings` before navigating to the Sound
                    // sub-page, and `BeepTestEditOpenBuzzer` navigates
                    // from Sound to here without re-seeding. Every exit path
                    // (BeepTestBuzzerSave / BeepTestBuzzerCancel) returns to
                    // the Sound sub-page. Reaching this arm with
                    // `edited_settings == None` indicates a programming error.
                    let edited = self.edited_settings.as_ref().expect(
                        "edited_settings must be Some when AppState is BeepTestSettings(Buzzer)",
                    );
                    build_beep_test_buzzer_picker(&self.config, &edited.sound)
                }
            },
        }]
        .spacing(SPACING)
        .padding(PADDING);

        match self.app_state {
            AppState::ConfirmScores => {}
            // The power page has its own Back button and no game controls.
            AppState::PowerPage => {}
            // BeepTest mode has its own bottom action row; the timeout ribbon
            // is a hockey/rugby concept and does not belong here.
            AppState::BeepTestPage => {}
            // BeepTest Settings pages also live inside the BeepTest hierarchy
            // and have no concept of timeouts. (Each sub-page renders its own
            // bottom filler that mimics the ribbon's vertical footprint, to
            // keep Fill-share proportions consistent with Hockey/Rugby.)
            AppState::BeepTestSettings(_) => {}
            _ => {
                main_view = main_view.push(build_timeout_ribbon(
                    &self.snapshot,
                    &self.tm,
                    self.config.mode,
                    self.timeout_revive.as_ref().map(|h| (h.color, h.phase)),
                ));
            }
        }

        // Paint the window background as a real element rather than relying on
        // iced's background clear, whose colour its damage tracking remembers
        // only once for all buffers (see `window_background_container`). Fill
        // in both directions with no padding, border or text colour, so it
        // cannot move anything.
        // Tag every tap with the screen it was drawn on, so `update` can drop one
        // that arrives after that screen has gone.
        let screen = screen_kind(&self.app_state);
        Element::from(
            iced::widget::container(main_view)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(window_background_container),
        )
        .map(move |message| Message::Tap {
            screen,
            message: Box::new(message),
        })
    }

    pub(super) fn subscription(&self) -> Subscription<Message> {
        // Portal event pump: forwards `PortalEvent`s from the
        // background portal task into the iced message loop. Registered
        // with a stable ID so iced 0.13 deduplicates it and we never
        // end up with two consumers racing on the same `Receiver`.
        let portal_rx_handle = self.portal_event_rx.clone();
        let portal_events =
            Subscription::run_with_id("portal-events", portal_event_stream(portal_rx_handle));

        // Pure UI-layer tick (1 Hz) so the 30-minute stuck-item
        // escalation reaches the screen without waiting for an
        // unrelated re-render. This is deliberately NOT derived from
        // the game clock, the penalty clocks, or the background task's
        // poll interval.
        let portal_tick =
            iced::time::every(std::time::Duration::from_secs(1)).map(|_| Message::PortalUiTick);

        let mut subs = vec![portal_events, portal_tick];

        // Game-clock stream is only relevant in game modes. In BeepTest
        // mode it would race with the BeepTest tick and overwrite our
        // cadence snapshot on the LED panel.
        if self.config.mode != Mode::BeepTest {
            subs.push(Subscription::run(time_updater));
        } else {
            // BeepTest tick (10 Hz) — drives the cadence engine forward
            // and ships snapshots to the LED panel.
            subs.push(
                iced::time::every(std::time::Duration::from_millis(100))
                    .map(|_| Message::BeepTestTick),
            );
        }

        if self.config.sound.sound_enabled && self.config.sound.manual_alarm_enabled {
            let key_press = keyboard::on_key_press(|key, _modifiers| {
                if matches!(key, Key::Named(Named::Space)) {
                    Some(Message::SpacebarPressed)
                } else {
                    None
                }
            });
            let key_release = keyboard::on_key_release(|key, _modifiers| {
                if matches!(key, Key::Named(Named::Space)) {
                    Some(Message::SpacebarReleased)
                } else {
                    None
                }
            });
            // mouse_area.on_release only fires when the cursor is still over the widget.
            // This global subscription catches the release anywhere in the window, so
            // alarm_held never gets stuck true if the user moves the mouse away first.
            let mouse_release = event::listen_with(|ev, _status, _window| match ev {
                iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    Some(Message::AlarmReleased)
                }
                _ => None,
            });
            subs.push(key_press);
            subs.push(key_release);
            subs.push(mouse_release);
        }

        Subscription::batch(subs)
    }

    pub fn application_style(&self, _theme: &Theme) -> Appearance {
        Appearance {
            background_color: window_background(),
            text_color: background_text_color(),
        }
    }
}

/// Cap numbers from a roster that are usable on the player grid.
///
/// Entries with no cap number are skipped — there is nothing to tap. Entries
/// outside `1..=99` are skipped too: every player-attribution page gates
/// `SelectPlayerNumber` on `page.max_val()`, which is 99, so a cap of 100+
/// would render a tappable cell that silently does nothing, and a cap of 0
/// would render a cell that can never highlight (0 already means "no player
/// selected" everywhere in the app — a team goal, on the goal page).
fn usable_cap_numbers(players: &[RosterPlayer]) -> Vec<u8> {
    players
        .iter()
        .filter_map(|p| p.number)
        .filter(|n| (1..=99).contains(n))
        .collect()
}

#[cfg(test)]
mod usable_cap_numbers_tests {
    use super::*;

    fn player(number: Option<u8>) -> RosterPlayer {
        RosterPlayer {
            number,
            name: String::new(),
            is_captain: false,
            is_vice_captain: false,
        }
    }

    #[test]
    fn unnumbered_players_are_skipped() {
        assert_eq!(usable_cap_numbers(&[player(None)]), Vec::<u8>::new());
    }

    #[test]
    fn in_range_numbers_pass_through() {
        assert_eq!(
            usable_cap_numbers(&[player(Some(1)), player(Some(7)), player(Some(99))]),
            vec![1, 7, 99]
        );
    }

    #[test]
    fn zero_is_filtered_out() {
        // 0 means "no player selected" (a team goal on the goal page); a
        // roster entry of 0 must not become a tappable, never-highlighting cell.
        assert_eq!(
            usable_cap_numbers(&[player(Some(0)), player(Some(5))]),
            vec![5]
        );
    }

    #[test]
    fn caps_above_ninety_nine_are_filtered_out() {
        // Every player page gates SelectPlayerNumber on max_val() == 99; a
        // cap of 100+ would be a dead cell.
        assert_eq!(
            usable_cap_numbers(&[player(Some(100)), player(Some(255)), player(Some(50))]),
            vec![50]
        );
    }
}

/// The portal-link selections an APPLY carries from the edit buffer to the live
/// app: the game source, the linked event, the chosen court, and the schedule
/// fetched for that event.
///
/// Grouped into one value, committed by one routine, because committing a
/// *subset* of the set is a silent failure rather than a visible one. The Game
/// and App pages commit these directly, but a change made while a game is in
/// progress defers to a confirmation arm — and those arms committed the game
/// number while dropping the court. Switching court mid-game therefore left the
/// refbox still believing it was on the old court, and it went on to offer that
/// court's games once the operator's own court had run out.
#[derive(Debug, Clone, PartialEq)]
struct LinkSelection {
    source: GameSource,
    event_id: Option<EventId>,
    court: Option<String>,
    schedule: Option<Schedule>,
}

impl LinkSelection {
    /// What the operator chose on the Game / App pages.
    fn from_edited(edited: &EditableSettings) -> Self {
        Self {
            source: edited.source,
            event_id: edited.current_event_id.clone(),
            court: edited.current_court.clone(),
            schedule: edited.schedule.clone(),
        }
    }

    /// A fresh manual slate: no event, no court, no schedule.
    fn manual() -> Self {
        Self {
            source: GameSource::Manual,
            event_id: None,
            court: None,
            schedule: None,
        }
    }
}

#[cfg(test)]
mod link_selection_tests {
    use super::*;

    fn event(id: &str) -> EventId {
        EventId::from_full(id).unwrap()
    }

    fn schedule_for(id: &str) -> Schedule {
        Schedule {
            event_id: event(id),
            games: Default::default(),
            non_game_entries: Vec::new(),
            groups: Vec::new(),
            timing_rules: Vec::new(),
            standings_order: None,
            final_results_order: None,
            referees_by_game_number: None,
        }
    }

    /// Every selection driven away from the `EditableSettings` default, and the
    /// event and the schedule deliberately given *different* ids, so a field
    /// taken from the wrong place cannot pass by coincidence.
    fn edited() -> EditableSettings {
        EditableSettings {
            source: GameSource::Custom,
            current_event_id: Some(event("events/11-A")),
            current_court: Some("Court 7".to_string()),
            schedule: Some(schedule_for("events/22-B")),
            ..Default::default()
        }
    }

    #[test]
    fn from_edited_carries_all_four_selections() {
        let link = LinkSelection::from_edited(&edited());

        assert_eq!(link.source, GameSource::Custom);
        assert_eq!(link.event_id, Some(event("events/11-A")));
        assert_eq!(link.court.as_deref(), Some("Court 7"));
        // The differing id is the point: this proves the schedule is copied from
        // `edited.schedule` rather than rebuilt from `current_event_id`.
        assert_eq!(link.schedule, Some(schedule_for("events/22-B")));
    }

    #[test]
    fn manual_clears_every_selection() {
        let link = LinkSelection::manual();

        assert_eq!(link.source, GameSource::Manual);
        assert_eq!(link.event_id, None);
        assert_eq!(link.court, None);
        assert_eq!(link.schedule, None);
    }
}

/// Copy the eight plain `Config` toggles owned by the App Options page out of the
/// staged edits. Returns `true` when `hide_time` changed, which the live Apply
/// path has to report to the update server.
///
/// A free function shared by both commit paths, rather than a method or two
/// copies of the field list, because the two paths drifting apart *is* the
/// defect this exists to prevent: the App page's Apply commits directly, while a
/// Hockey ↔ Rugby change defers its commit to the `RestartAndApply` confirmation
/// arm, which for a long time committed only the mode and silently dropped the
/// rest.
///
/// `mode` is deliberately NOT handled here: its side effects differ between the
/// two paths (the portal-queue flush) and it needs `&mut self`. The source,
/// event, court and schedule are handled by the `&mut self` sibling
/// [`RefBoxApp::commit_link_selection`], for exactly the same anti-drift reason.
fn commit_app_toggles(config: &mut Config, edited: &EditableSettings) -> bool {
    config.collect_scorer_cap_num = edited.collect_scorer_cap_num;
    config.track_fouls_and_warnings = edited.track_fouls_and_warnings;
    config.force_keypad_numbers = edited.force_keypad_numbers;
    config.show_behind_schedule_time = edited.show_behind_schedule_time;
    config.confirm_score = edited.confirm_score;
    config.audible_countdown = edited.audible_countdown;
    config.live_updates = edited.live_updates;
    let hide_time_changed = config.hide_time != edited.hide_time;
    config.hide_time = edited.hide_time;
    hide_time_changed
}

#[cfg(test)]
mod commit_app_toggles_tests {
    use super::*;

    /// All eight toggles set to the opposite of their `Config` default, so a
    /// missing assignment cannot pass by coincidence.
    fn all_flipped() -> EditableSettings {
        EditableSettings {
            collect_scorer_cap_num: false,
            track_fouls_and_warnings: true,
            show_behind_schedule_time: false,
            confirm_score: false,
            audible_countdown: true,
            hide_time: true,
            force_keypad_numbers: true,
            live_updates: false,
            ..Default::default()
        }
    }

    #[test]
    fn all_seven_toggles_are_copied() {
        let mut config = Config::default();

        commit_app_toggles(&mut config, &all_flipped());

        assert!(!config.collect_scorer_cap_num);
        assert!(config.track_fouls_and_warnings);
        assert!(!config.show_behind_schedule_time);
        assert!(!config.confirm_score);
        assert!(config.audible_countdown);
        assert!(config.hide_time);
        assert!(config.force_keypad_numbers);
        assert!(!config.live_updates);
    }

    #[test]
    fn all_seven_toggles_are_copied_the_other_way() {
        // Guards against a hardcoded assignment rather than a copy: the same
        // eight fields driven back in the opposite direction. All eight start
        // `true` so that committing an all-default (all-false) EditableSettings
        // has to change every one of them — starting from `all_flipped()` would
        // leave four already false, and their assertions would then pass even
        // with the assignment deleted.
        let mut config = Config {
            collect_scorer_cap_num: true,
            track_fouls_and_warnings: true,
            show_behind_schedule_time: true,
            confirm_score: true,
            audible_countdown: true,
            hide_time: true,
            force_keypad_numbers: true,
            live_updates: true,
            ..Default::default()
        };
        let edited = EditableSettings::default();

        commit_app_toggles(&mut config, &edited);

        assert_eq!(config.collect_scorer_cap_num, edited.collect_scorer_cap_num);
        assert_eq!(
            config.track_fouls_and_warnings,
            edited.track_fouls_and_warnings
        );
        assert_eq!(
            config.show_behind_schedule_time,
            edited.show_behind_schedule_time
        );
        assert_eq!(config.confirm_score, edited.confirm_score);
        assert_eq!(config.audible_countdown, edited.audible_countdown);
        assert_eq!(config.hide_time, edited.hide_time);
        assert_eq!(config.force_keypad_numbers, edited.force_keypad_numbers);
        assert_eq!(config.live_updates, edited.live_updates);
    }

    #[test]
    fn hide_time_change_is_reported() {
        let mut config = Config::default();
        assert!(!config.hide_time, "test assumes the default is off");
        let edited = EditableSettings {
            hide_time: true,
            ..Default::default()
        };

        assert!(commit_app_toggles(&mut config, &edited));
    }

    #[test]
    fn unchanged_hide_time_is_not_reported() {
        // The live Apply path messages the update server only on a real change.
        let mut config = Config::default();
        let edited = EditableSettings {
            hide_time: config.hide_time,
            ..Default::default()
        };
        assert!(!commit_app_toggles(&mut config, &edited));

        config.hide_time = true;
        let edited = EditableSettings {
            hide_time: true,
            ..Default::default()
        };
        assert!(!commit_app_toggles(&mut config, &edited));
    }

    #[test]
    fn only_the_seven_toggles_are_written() {
        // `mode` and `source` must NOT be committed by this helper. Both have
        // side effects that differ between the two commit paths — the mode
        // confirmation and the portal-queue flush — so they stay with the
        // callers. Adding them here would bypass both.
        //
        // Compared whole-struct rather than field by field, so this also fails
        // if a field is dropped from the helper, or if any other Config field
        // (game, sound, custom_site, display_mode, ...) is written. Drift
        // between the two commit paths is the defect the helper exists to
        // prevent, so the guard is deliberately exhaustive rather than a list
        // of the fields someone thought to name.
        let mut config = Config::default();
        let edited = EditableSettings {
            mode: Mode::Rugby,
            source: GameSource::Portal,
            ..all_flipped()
        };
        assert_ne!(
            config.mode, edited.mode,
            "test needs an edited mode that differs from the default"
        );
        assert_ne!(
            config.source, edited.source,
            "test needs an edited source that differs from the default"
        );

        let mut expected = config.clone();
        expected.collect_scorer_cap_num = edited.collect_scorer_cap_num;
        expected.track_fouls_and_warnings = edited.track_fouls_and_warnings;
        expected.show_behind_schedule_time = edited.show_behind_schedule_time;
        expected.confirm_score = edited.confirm_score;
        expected.audible_countdown = edited.audible_countdown;
        expected.hide_time = edited.hide_time;
        expected.force_keypad_numbers = edited.force_keypad_numbers;
        expected.live_updates = edited.live_updates;

        commit_app_toggles(&mut config, &edited);

        assert_eq!(config, expected);
    }
}

/// The LAST 10 SECONDS COUNTDOWN page, opened on the App page's staged
/// values so it shows what the operator has already chosen. SHOW COUNTDOWN is
/// stored inverted, as `hide_time`.
fn countdown_editor_for(edited: &EditableSettings) -> AppState {
    AppState::CountdownEditor {
        show_countdown: !edited.hide_time,
        audible_countdown: edited.audible_countdown,
    }
}

/// Flip one of the countdown page's staged switches. Returns `false`, and
/// changes nothing, when `state` is not that page or `param` is not one of its
/// two switches.
fn toggle_countdown_editor(state: &mut AppState, param: BoolGameParameter) -> bool {
    let AppState::CountdownEditor {
        show_countdown,
        audible_countdown,
    } = state
    else {
        return false;
    };
    match param {
        BoolGameParameter::HideTime => *show_countdown ^= true,
        BoolGameParameter::AudibleCountdown => *audible_countdown ^= true,
        _ => return false,
    }
    true
}

/// The countdown page's APPLY: write its two switches into the App page's
/// staged edit. Never into `Config` -- the App page's own APPLY saves them.
fn stage_countdown_edit(
    edited: &mut EditableSettings,
    show_countdown: bool,
    audible_countdown: bool,
) {
    edited.hide_time = !show_countdown;
    edited.audible_countdown = audible_countdown;
}

#[cfg(test)]
mod countdown_editor_tests {
    use super::*;

    /// The App page's entry snapshot, as `capture_snapshot_for` takes it.
    fn app_entry(edited: &EditableSettings) -> PageEntrySnapshot {
        PageEntrySnapshot::App {
            source: edited.source,
            current_event_id: edited.current_event_id.clone(),
            current_court: edited.current_court.clone(),
            schedule: edited.schedule.clone(),
            mode: edited.mode,
            collect_scorer_cap_num: edited.collect_scorer_cap_num,
            track_fouls_and_warnings: edited.track_fouls_and_warnings,
            force_keypad_numbers: edited.force_keypad_numbers,
            show_behind_schedule_time: edited.show_behind_schedule_time,
            confirm_score: edited.confirm_score,
            hide_time: edited.hide_time,
            audible_countdown: edited.audible_countdown,
            live_updates: edited.live_updates,
        }
    }

    fn staged(state: &AppState) -> (bool, bool) {
        match *state {
            AppState::CountdownEditor {
                show_countdown,
                audible_countdown,
            } => (show_countdown, audible_countdown),
            ref other => panic!("not the countdown editor: {other:?}"),
        }
    }

    #[test]
    fn countdown_editor_opens_on_the_staged_values() {
        // SHOW COUNTDOWN is stored inverted, as `hide_time`.
        for (hide_time, audible_countdown) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let edited = EditableSettings {
                hide_time,
                audible_countdown,
                ..Default::default()
            };
            assert_eq!(
                staged(&countdown_editor_for(&edited)),
                (!hide_time, audible_countdown)
            );
        }
    }

    #[test]
    fn countdown_editor_apply_stages_into_app_page() {
        let config = Config::default();
        let mut edited = EditableSettings {
            hide_time: config.hide_time,
            audible_countdown: config.audible_countdown,
            ..Default::default()
        };
        // Taken when App Options opened; returning from the editor must not
        // re-take it, or APPLY on App Options never enables.
        let entry = app_entry(&edited);

        let mut state = countdown_editor_for(&edited);
        assert!(toggle_countdown_editor(
            &mut state,
            BoolGameParameter::AudibleCountdown
        ));
        // The toggle is staged in the editor, not yet in the App page's edit.
        assert_eq!(edited.audible_countdown, config.audible_countdown);

        let (show_countdown, audible_countdown) = staged(&state);
        stage_countdown_edit(&mut edited, show_countdown, audible_countdown);

        assert_eq!(edited.audible_countdown, !config.audible_countdown);
        assert_eq!(edited.hide_time, config.hide_time);
        assert_eq!(config, Config::default(), "APPLY here never saves");
        assert!(page_has_changes(ConfigPage::App, &edited, Some(&entry)));
    }

    #[test]
    fn countdown_editor_show_is_written_inverted() {
        let mut edited = EditableSettings {
            hide_time: false,
            ..Default::default()
        };
        let entry = app_entry(&edited);
        let mut state = countdown_editor_for(&edited);
        assert!(toggle_countdown_editor(
            &mut state,
            BoolGameParameter::HideTime
        ));
        assert!(!staged(&state).0, "SHOW COUNTDOWN now NO");

        let (show_countdown, audible_countdown) = staged(&state);
        stage_countdown_edit(&mut edited, show_countdown, audible_countdown);

        assert!(edited.hide_time);
        assert!(page_has_changes(ConfigPage::App, &edited, Some(&entry)));
    }

    #[test]
    fn countdown_editor_cancel_discards() {
        let edited = EditableSettings {
            hide_time: true,
            audible_countdown: false,
            ..Default::default()
        };
        let before = edited.clone();
        let entry = app_entry(&edited);

        let mut state = countdown_editor_for(&edited);
        assert!(toggle_countdown_editor(
            &mut state,
            BoolGameParameter::HideTime
        ));
        assert!(toggle_countdown_editor(
            &mut state,
            BoolGameParameter::AudibleCountdown
        ));
        // CANCEL stages nothing: both toggles lived only in the editor state.

        assert_eq!(edited, before);
        assert!(!page_has_changes(ConfigPage::App, &edited, Some(&entry)));
    }

    #[test]
    fn countdown_toggle_outside_the_editor_is_refused() {
        let mut state = AppState::EditGameConfig(ConfigPage::App);
        assert!(!toggle_countdown_editor(
            &mut state,
            BoolGameParameter::AudibleCountdown
        ));
        assert!(matches!(state, AppState::EditGameConfig(ConfigPage::App)));
    }
}

/// Decide whether a remembered link note should be restored at startup: it must
/// be fresh (within the freshness window), belong to the same portal as the
/// current mode (a UWH note is never restored into UWR), and belong to the site
/// the refbox is configured for.
fn decide_restore(
    note: &crate::portal_manager::link_session::LinkSessionFile,
    now: time::OffsetDateTime,
    current_mode: Mode,
    current_site: &NoteSite,
) -> bool {
    use crate::portal_manager::link_session::{FRESHNESS_WINDOW, is_fresh};
    // A note belongs to one site, and an event id cannot say which — ids collide
    // between the Portal and a custom site by design. Restoring across sites
    // would hand the operator another server's court and game, which is why a
    // custom session's note used to be ignored outright rather than matched.
    // A correctness guard, not a freshness question, so it comes first.
    if note.site != *current_site {
        return false;
    }
    // A link for a different portal (UWR vs UWH) is never restored, regardless
    // of timing — that is a correctness guard, not a freshness question.
    if crosses_portal(note.mode, current_mode) {
        return false;
    }
    // A Raspberry Pi has no battery-backed clock, so it can boot with a time
    // that has not yet been corrected by the network. If `now` reads *earlier*
    // than when the link was last saved, the clock is plainly not trustworthy
    // yet — and the link is therefore genuinely recent. Restore it rather than
    // discard a fresh link on the strength of a bad clock. The token is
    // re-verified against the portal after restore, so this is safe.
    if now < note.last_active {
        return true;
    }
    // Trustworthy clock: restore only while the link is within the window.
    is_fresh(note.last_active, now, FRESHNESS_WINDOW)
}

#[cfg(test)]
mod site_target_tests {
    use super::*;

    fn custom(url: &str) -> CustomSite {
        CustomSite {
            url: url.to_string(),
            token: String::new(),
        }
    }

    /// The typed scheme decides whether TLS is demanded — this is what removes
    /// the `--allow-http` launch flag for a third-party site. The launch flag
    /// passed here is `true` (https demanded) precisely to prove it is ignored
    /// for a custom address.
    #[test]
    fn custom_http_site_does_not_demand_tls() {
        let target = site_target(
            GameSource::Custom,
            Mode::Hockey6V6,
            &custom("http://scoreboard.local:8099/api/events/1234-A"),
            true,
        )
        .unwrap();
        assert_eq!(target.kind, SiteKind::Custom);
        assert_eq!(target.base_url.expose(), "http://scoreboard.local:8099");
        assert!(!target.require_https);
    }

    #[test]
    fn custom_https_site_demands_tls() {
        let target = site_target(
            GameSource::Custom,
            Mode::Hockey6V6,
            &custom("https://scoreboard.example/api/events/1234-A"),
            false,
        )
        .unwrap();
        assert_eq!(target.base_url.expose(), "https://scoreboard.example");
        assert!(target.require_https);
    }

    /// An address that cannot be used asks for no change, leaving the client
    /// where it is rather than pointing it at nothing.
    #[test]
    fn unusable_custom_address_asks_for_no_change() {
        for url in [
            "",
            "   ",
            "scoreboard.local/api/events/1234-A",
            "http://x/api",
        ] {
            assert!(
                site_target(GameSource::Custom, Mode::Hockey6V6, &custom(url), false).is_none(),
                "{url:?} should not produce a target"
            );
        }
    }

    /// Changing only the event inside the address still counts as a different
    /// target, so editing it meets the same guards as changing the host. The
    /// client itself is unaffected — both share a base URL.
    #[test]
    fn a_different_event_is_a_different_target() {
        let a = site_target(
            GameSource::Custom,
            Mode::Hockey6V6,
            &custom("http://scoreboard.local:8099/api/events/1234-A"),
            false,
        )
        .unwrap();
        let b = site_target(
            GameSource::Custom,
            Mode::Hockey6V6,
            &custom("http://scoreboard.local:8099/api/events/1234-B"),
            false,
        )
        .unwrap();
        assert_eq!(a.base_url, b.base_url);
        assert_ne!(a, b);
    }

    // ---- Credentials must never reach a log ----
    //
    // A custom site address is stored exactly as the operator typed it, so
    // `https://user:password@host/...` used to reach the log file verbatim --
    // and on a Pi those logs rotate to disk and get shared when something is
    // being diagnosed. The redaction itself lives in `custom_site`, and is
    // tested there; what these pin are the log lines built here.

    const LEAKY: &str = "https://scorekeeper:hunter2@scoreboard.local:8099/api/1234-A";

    /// SiteTarget derives Debug, so dumping a whole target must be safe too.
    #[test]
    fn a_whole_site_target_never_prints_credentials() {
        assert!(!format!("{:?}", custom_target(LEAKY)).contains("hunter2"));
        assert!(!format!("{:?}", target(LEAKY, true)).contains("hunter2"));
    }

    /// The exact line Eric saw leak during the PR #2744 walkthrough. It calls the real builder
    /// rather than re-typing the message, so reaching for `expose()` at the log site turns this
    /// red -- which is the only reason it is worth having on top of the redaction's own tests.
    ///
    /// Both kinds are checked: a custom site is the one an operator types a password into, and it
    /// is the arm that would otherwise go unexercised.

    #[test]
    fn a_stale_login_answer_files_no_key_anywhere() {
        // Before the site stamp there was no `issued_at` to compare and the key was written
        // unconditionally, so this assertion had nothing to hold on to.
        let mut config = Config::default();
        config.store_access_key(
            "https://api.uwhportal.com",
            &ev("current"),
            "ORIGINAL-KEY".into(),
        );
        assert!(!file_login_key(
            &mut config,
            "https://api.uwhportal.com",
            &ev("current"),
            3,
            4,
            "FROM-A-SITE-WE-LEFT".to_string()
        ));
        assert_eq!(
            config.access_key_for("https://api.uwhportal.com", &ev("current")),
            Some("ORIGINAL-KEY")
        );
    }

    #[test]
    fn a_current_login_answer_is_filed_against_its_own_site_and_event_only() {
        let mut config = Config::default();
        config.store_access_key(
            "https://api.uwhportal.com",
            &ev("first"),
            "FIRST-KEY".into(),
        );
        assert!(file_login_key(
            &mut config,
            "https://api.uwhportal.com",
            &ev("second"),
            4,
            4,
            "SECOND-KEY".to_string()
        ));
        assert_eq!(
            config.access_key_for("https://api.uwhportal.com", &ev("second")),
            Some("SECOND-KEY")
        );
        assert_eq!(
            config.access_key_for("https://api.uwhportal.com", &ev("first")),
            Some("FIRST-KEY"),
            "a login for one event must never overwrite the key filed for another"
        );
    }

    /// A fetch carries the key filed for the event it is asking about. This is the half that
    /// broke on 2026-09-04: the key was chosen from the *linked* event, so the first fetch after a
    /// login went out with no credential at all and the court list hung.
    #[test]
    fn a_request_carries_the_key_filed_for_the_event_it_asks_for() {
        let mut config = Config::default();
        // Keyed off the target's own address, not a literal: `portal_target` reads
        // UWH_PORTAL_URL_OVERRIDE at runtime, and with that exported -- the documented dev-portal
        // workflow -- a hard-coded site made this test fail and its two negative siblings pass
        // for the wrong reason.
        let target = portal_target(Mode::Hockey6V6, false);
        config.store_access_key(target.base_url.expose(), &ev("asked-about"), "KEY-B".into());
        let client = client_for_event(&target, &config, &ev("asked-about")).unwrap();
        assert!(client.has_token(), "a key is on file for this event");
    }

    /// ...and one filed for a different event is never substituted. A client that fell back to
    /// "any key for this site" would pass the test above and still send one event's credential to
    /// a request about another.
    #[test]
    fn a_request_for_an_event_with_no_key_is_not_made_at_all() {
        let mut config = Config::default();
        let target = portal_target(Mode::Hockey6V6, false);
        config.store_access_key(target.base_url.expose(), &ev("other"), "KEY-A".into());
        assert!(
            client_for_event(&target, &config, &ev("asked-about")).is_none(),
            "a key filed for another event must never be substituted -- and a client carrying no \
             credential would send the privileged fetch unauthenticated, which a permissive site \
             would answer as though the refbox were entitled to the data"
        );
    }

    /// The pre-upgrade `[uwhportal] token` is kept in the file and never used as a credential:
    /// adoption was dropped on 2026-09-01, so an upgrading operator logs in exactly once.
    ///
    /// Replaces a test that asserted `build_site_client` carries no key. That was true but could
    /// not fail -- the function no longer receives the config it was set up with, so the
    /// assertion held no matter what the config said.
    #[test]
    fn a_legacy_token_is_never_sent_as_an_access_key() {
        let mut config = Config::default();
        config.uwhportal.token = "LEGACY-KEY".into();
        let target = portal_target(Mode::Hockey6V6, false);
        assert!(
            client_for_event(&target, &config, &ev("abc")).is_none(),
            "the legacy slot is retained for rollback, never sent"
        );
    }

    #[test]
    fn a_login_log_line_never_calls_a_custom_site_the_portal() {
        assert_eq!(
            login_site_name(SiteKind::Portal, Mode::Hockey6V6),
            "the UWH Portal"
        );
        assert_eq!(
            login_site_name(SiteKind::Portal, Mode::Rugby),
            "the UWR Portal"
        );
        // BeepTest has no portal name; the line must not degrade to "the  Portal".
        assert_eq!(
            login_site_name(SiteKind::Portal, Mode::BeepTest),
            "the portal"
        );
        let custom = login_site_name(SiteKind::Custom, Mode::Hockey6V6);
        assert_eq!(custom, "the custom site");
        assert!(
            !custom.contains("Portal"),
            "a third-party login must not be reported as a Portal login"
        );
    }

    #[test]
    fn the_repoint_log_line_cannot_carry_credentials() {
        for target in [custom_target(LEAKY), target(LEAKY, true)] {
            let line = repoint_log_line(&target);
            assert!(!line.contains("hunter2"), "leaked: {line}");
            assert!(!line.contains("scorekeeper"), "leaked: {line}");
            // Still says which site, or the line is not worth logging.
            assert!(line.contains("scoreboard.local"), "unusable: {line}");
        }
    }

    /// The https-policy explanation formats an address too, and is a plain function, so a
    /// credentialed target is one line to check and would otherwise be pinned by nothing.
    #[test]
    fn the_https_policy_explanation_cannot_carry_credentials() {
        let mut target = custom_target("http://scorekeeper:hunter2@scoreboard.local:8099");
        target.require_https = true;
        let msg = https_policy_conflict(&target).expect("plain http under the https rule");
        assert!(!msg.contains("hunter2"), "leaked: {msg}");
    }

    /// The game feed reaches every device on the pool LAN, so it matters more than any log file.
    #[test]
    fn the_game_feed_never_publishes_credentials() {
        let published = published_site_address(&custom_target(LEAKY)).expect("a usable site");
        assert!(!published.contains("hunter2"), "leaked: {published}");
        assert!(!published.contains("scorekeeper"), "leaked: {published}");
        assert_eq!(published, "https://scoreboard.local:8099/api/1234-A");
    }

    /// ...and publishes nothing at all, rather than a guess, for an address it cannot vouch for.
    #[test]
    fn the_game_feed_publishes_nothing_it_cannot_vouch_for() {
        let target = custom_target(r"https://scoreboard.local\scorekeeper:hunter2@pool");
        assert_eq!(published_site_address(&target), None);
    }

    /// The two error lines that also name an address.
    #[test]
    fn the_client_failure_lines_cannot_carry_credentials() {
        let target = custom_target(LEAKY);
        let started = client_start_failure_log_line(&target, &"connection refused");
        assert!(!started.contains("hunter2"), "leaked: {started}");
        let none = no_client_log_line(&target);
        assert!(!none.contains("hunter2"), "leaked: {none}");
    }

    /// The same trace line carries the Portal access key. This is the live path: a successful
    /// link arrives as `RecvPortalToken(Success(<key>))`, and `trace!("Handling message:
    /// {message:?}")` runs on it like any other.
    ///
    /// Checked through the message rather than through `PortalTokenResponse` alone, because it is
    /// the message that reaches the log -- the type having a safe `Debug` is only useful if
    /// nothing between it and the log undoes that.
    #[test]
    fn a_traced_message_never_carries_a_portal_token() {
        const SECRET: &str = "s3cret-access-key";
        let message = Message::RecvPortalToken(
            PortalTokenResponse::Success(SECRET.to_string()),
            ev("abc"),
            0,
        );
        assert!(
            !format!("{message:?}").contains(SECRET),
            "leaked: {message:?}"
        );
    }

    /// The app state is traced too (`trace!("AppState changed to {:?}", ...)`), and one of its
    /// variants nests a `PortalTokenResponse` inside a `ConfirmationKind`. Nothing can put a token
    /// there today -- the view has an `unreachable!()` for exactly that case, because a *failed*
    /// link is the only thing that builds it -- so this is not a leak that exists. It is here so
    /// that if the type ever does travel that way, the redaction still holds through two layers of
    /// derived `Debug`, which is the whole reason the guard lives on the type and not at the log.
    #[test]
    fn a_nested_token_is_still_redacted_through_derived_debug() {
        const SECRET: &str = "s3cret-access-key";
        let state = AppState::ConfirmationPage(ConfirmationKind::UwhPortalLinkFailed(
            PortalTokenResponse::Success(SECRET.to_string()),
        ));
        assert!(!format!("{state:?}").contains(SECRET), "leaked: {state:?}");
    }

    /// Every message is Debug-logged at trace level, which runs on every keystroke, so what the
    /// operator is part-way through typing must not be in it.
    #[test]
    fn a_half_typed_address_is_not_traced() {
        let msg = Message::CustomSiteUrlChanged(LEAKY.to_string().into());
        assert!(!format!("{msg:?}").contains("hunter2"), "leaked: {msg:?}");
    }

    /// The startup line names why the address is unusable and never the address itself: the
    /// address is precisely the string that would not parse, and an unparsed string cannot be
    /// shown to be free of a password.
    #[test]
    fn the_startup_unusable_address_line_cannot_carry_credentials() {
        for leaky in [
            "scorekeeper:hunter2@scoreboard.local:8099/api/1234-A",
            "https://scorekeeper:hunter2@scoreboard.local:8099",
            r"https://scoreboard.local\scorekeeper:hunter2@pool",
            "foo:/scorekeeper:hunter2@host",
        ] {
            let reason = custom_site::parse_custom_site(leaky).expect_err("unusable");
            let line = unusable_saved_address_log_line(reason, "starting with manual games");
            assert!(!line.contains("hunter2"), "leaked: {line}");
            assert!(!line.contains("scorekeeper"), "leaked: {line}");
        }
    }

    /// ...and still says something worth reading. An empty address is much the commonest reason
    /// this line fires, and naming that beats echoing a blank string back.
    #[test]
    fn the_startup_unusable_address_line_says_what_is_wrong() {
        let reason = custom_site::parse_custom_site("").expect_err("empty is unusable");
        assert!(
            unusable_saved_address_log_line(reason, "starting with manual games").contains("Empty"),
            "should name the reason"
        );
        let reason =
            custom_site::parse_custom_site("https://scoreboard.local:8099").expect_err("no /api/");
        assert!(
            unusable_saved_address_log_line(reason, "starting with manual games")
                .contains("MissingApiSegment"),
            "should name the reason"
        );
    }

    /// Manual never repoints: results already queued must keep going to the
    /// site they were queued for, not follow the operator to the portal.
    #[test]
    fn manual_asks_for_no_change() {
        assert!(
            site_target(
                GameSource::Manual,
                Mode::Hockey6V6,
                &custom("http://scoreboard.local:8099/api/events/1234-A"),
                false,
            )
            .is_none()
        );
    }

    /// A custom target -- the kind an operator actually types a password into.
    fn custom_target(address: &str) -> SiteTarget {
        SiteTarget {
            kind: SiteKind::Custom,
            base_url: address.to_string().into(),
            require_https: address.starts_with("https://"),
            address: address.to_string().into(),
        }
    }

    fn target(base_url: &str, require_https: bool) -> SiteTarget {
        SiteTarget {
            kind: SiteKind::Portal,
            base_url: base_url.to_string().into(),
            require_https,
            address: base_url.to_string().into(),
        }
    }

    /// `https_only` refuses a plain-http address inside `reqwest`, which reports
    /// it as "builder error for url" — wording that names neither the cause nor
    /// the remedy, and that repeats on every call. This is the one line that
    /// says both, so both must be in it: the address that will be refused, and
    /// the flag that would allow it.
    #[test]
    fn a_plain_http_address_under_the_https_rule_is_explained() {
        let msg = https_policy_conflict(&target("http://127.0.0.1:9099", true))
            .expect("a plain-http address under the https rule must be explained");
        assert!(msg.contains("http://127.0.0.1:9099"), "{msg}");
        assert!(msg.contains("--allow-http"), "{msg}");
    }

    /// Nothing to explain when nothing will be refused. An https address always
    /// works, and a plain-http address is fine once the rule is off — which is
    /// how every plain-http custom site already runs, with no flag.
    #[test]
    fn an_address_that_will_work_is_not_explained() {
        assert!(https_policy_conflict(&target("https://api.uwhportal.com", true)).is_none());
        assert!(https_policy_conflict(&target("http://scoreboard.local:8099", false)).is_none());
    }

    /// A URL scheme is case-insensitive and `reqwest` lowercases it before
    /// deciding, so `HTTPS://…` is sent normally. Announcing that every request
    /// "will all fail" over an address that in fact works would be a worse
    /// error than the opaque one this replaced.
    #[test]
    fn an_uppercase_scheme_that_will_work_is_not_explained() {
        assert!(https_policy_conflict(&target("HTTPS://api.uwhportal.com", true)).is_none());
    }

    /// The portal keeps taking its TLS requirement from the launch flag, and
    /// never from a custom address. (The address itself is not asserted: it can
    /// legitimately come from the developer override environment variable.)
    #[test]
    fn portal_takes_tls_from_the_launch_flag() {
        let site = custom("http://scoreboard.local:8099/api/events/1234-A");
        for require_https in [true, false] {
            let target =
                site_target(GameSource::Portal, Mode::Hockey6V6, &site, require_https).unwrap();
            assert_eq!(target.kind, SiteKind::Portal);
            assert_eq!(target.require_https, require_https);
            assert!(!target.base_url.expose().contains("scoreboard.local"));
        }
    }

    /// Whether the live client can answer for a source. A staged source the
    /// client has not moved to yet cannot be fetched from, and asking anyway is
    /// how a portal event id ended up being sent to somebody's own server.
    #[test]
    fn site_serves_only_its_own_source() {
        assert!(site_serves(SiteKind::Portal, GameSource::Portal));
        assert!(!site_serves(SiteKind::Portal, GameSource::Custom));
        assert!(site_serves(SiteKind::Custom, GameSource::Custom));
        assert!(!site_serves(SiteKind::Custom, GameSource::Portal));
        // Manual fetches nothing, so no site serves it.
        assert!(!site_serves(SiteKind::Portal, GameSource::Manual));
        assert!(!site_serves(SiteKind::Custom, GameSource::Manual));
    }

    fn ev(id: &str) -> EventId {
        EventId::from_full(format!("events/{id}")).unwrap()
    }
}

#[cfg(test)]
mod restore_tests {
    use super::*;
    use crate::portal_manager::link_session::LinkSessionFile;

    fn note(last_active: time::OffsetDateTime, mode: Mode) -> LinkSessionFile {
        LinkSessionFile {
            version: LinkSessionFile::CURRENT_VERSION,
            event_id: EventId::from_full("events/2113-A").unwrap(),
            court: Some("1".into()),
            current_game: Some("G1".into()),
            last_played: None,
            last_played_start: None,
            mode,
            site: NoteSite::Portal,
            last_active,
        }
    }

    fn custom(address: &str) -> NoteSite {
        NoteSite::Custom {
            address: address.to_string(),
        }
    }

    const SITE_A: &str = "http://scoreboard.local:8099/api/events/1234-A";
    const SITE_B: &str = "http://other.local:8099/api/events/1234-A";

    /// The point of the whole change: a custom session's note is restored, where it
    /// used to be written and then ignored because an event id could not say which
    /// site it belonged to.
    #[test]
    fn a_custom_note_restores_into_the_same_address() {
        let now = time::OffsetDateTime::now_utc();
        let n = LinkSessionFile {
            site: custom(SITE_A),
            ..note(now - time::Duration::hours(2), Mode::Hockey6V6)
        };
        assert!(decide_restore(&n, now, Mode::Hockey6V6, &custom(SITE_A)));
    }

    /// Two third-party sites deliberately reuse portal-style event and game
    /// numbering, so a note from one names real games on the other — just the wrong
    /// ones. The address is what separates them.
    #[test]
    fn a_custom_note_does_not_restore_into_a_different_address() {
        let now = time::OffsetDateTime::now_utc();
        let n = LinkSessionFile {
            site: custom(SITE_A),
            ..note(now - time::Duration::hours(2), Mode::Hockey6V6)
        };
        assert!(!decide_restore(&n, now, Mode::Hockey6V6, &custom(SITE_B)));
    }

    /// A custom address includes the event, so editing only the event in the URL
    /// invalidates the note for free — no separate event check needed.
    #[test]
    fn a_custom_note_does_not_restore_after_the_event_in_the_url_changes() {
        let now = time::OffsetDateTime::now_utc();
        let n = LinkSessionFile {
            site: custom(SITE_A),
            ..note(now - time::Duration::hours(2), Mode::Hockey6V6)
        };
        let same_host_new_event = custom("http://scoreboard.local:8099/api/events/9999-A");
        assert!(!decide_restore(
            &n,
            now,
            Mode::Hockey6V6,
            &same_host_new_event
        ));
    }

    #[test]
    fn a_custom_note_does_not_restore_into_the_portal() {
        let now = time::OffsetDateTime::now_utc();
        let n = LinkSessionFile {
            site: custom(SITE_A),
            ..note(now - time::Duration::hours(2), Mode::Hockey6V6)
        };
        assert!(!decide_restore(&n, now, Mode::Hockey6V6, &NoteSite::Portal));
    }

    /// What the old blanket skip achieved, now enforced by the site check rather
    /// than by refusing to look: a Portal note must never move a refbox off the
    /// custom site its operator configured.
    #[test]
    fn a_portal_note_does_not_restore_into_a_custom_site() {
        let now = time::OffsetDateTime::now_utc();
        let n = note(now - time::Duration::hours(2), Mode::Hockey6V6);
        assert!(!decide_restore(&n, now, Mode::Hockey6V6, &custom(SITE_A)));
    }

    #[test]
    fn fresh_same_portal_restores() {
        let now = time::OffsetDateTime::now_utc();
        let n = note(now - time::Duration::hours(20), Mode::Hockey6V6);
        assert!(decide_restore(&n, now, Mode::Hockey6V6, &NoteSite::Portal));
        // 3v3 shares the UWH portal with 6v6 → still restore
        assert!(decide_restore(&n, now, Mode::Hockey3V3, &NoteSite::Portal));
    }

    #[test]
    fn stale_does_not_restore() {
        // Trustworthy clock, link older than the 120h window → dormant.
        let now = time::OffsetDateTime::now_utc();
        let n = note(now - time::Duration::hours(121), Mode::Hockey6V6);
        assert!(!decide_restore(&n, now, Mode::Hockey6V6, &NoteSite::Portal));
    }

    #[test]
    fn clock_behind_save_restores() {
        // Pi booted with an uncorrected clock: `now` reads earlier than the
        // link was saved. The clock is untrustworthy and the link is genuinely
        // recent, so it must restore (this is the bad-boot-clock fix).
        let now = time::OffsetDateTime::now_utc();
        let n = note(now + time::Duration::hours(3), Mode::Hockey6V6);
        assert!(decide_restore(&n, now, Mode::Hockey6V6, &NoteSite::Portal));
    }

    #[test]
    fn clock_behind_save_does_not_override_cross_portal() {
        // The cross-portal guard wins even when the clock looks untrustworthy.
        let now = time::OffsetDateTime::now_utc();
        let n = note(now + time::Duration::hours(3), Mode::Hockey6V6);
        assert!(!decide_restore(&n, now, Mode::Rugby, &NoteSite::Portal));
    }

    #[test]
    fn cross_portal_does_not_restore() {
        let now = time::OffsetDateTime::now_utc();
        let n = note(now, Mode::Hockey6V6);
        // Rugby uses the UWR portal → must NOT restore a UWH note
        assert!(!decide_restore(&n, now, Mode::Rugby, &NoteSite::Portal));
    }
}

/// What a schedule says is next on this court.
///
/// The last three are all "nothing is next" and are **displayed identically**.
/// They are kept apart so an empty court or an unreadable schedule is never
/// mistaken for a completed one — that conflation is what caused the original
/// defects.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NextGameFromSchedule {
    Game(GameNumber),
    /// The schedule was read and holds nothing after the anchor.
    CourtFinished,
    /// The schedule was read and this court has no games at all.
    NothingScheduled,
    /// The schedule was read but the refbox holds no history for this court, so
    /// it cannot know which games are already played. Requires an operator pick.
    NeedsPick,
    /// Nothing can be judged: no court selected, or no usable anchor.
    Unknown,
}

/// Log one line for each skipped game (forfeited or not played) on `court` that
/// starts after `after` and before `until` — every game an automatic next-game
/// choice stepped past. `None` for `until` means no playable game was found, so
/// every later skipped game on the court was passed over.
fn log_skipped_games(
    schedule: &Schedule,
    court: &str,
    after: time::OffsetDateTime,
    until: Option<time::OffsetDateTime>,
) {
    let until = until.unwrap_or(time::PrimitiveDateTime::MAX.assume_utc());
    for game in schedule.skipped_games_on_court_between(court, after, until) {
        if let Some(reason) = game.skip_reason() {
            info!("Skipping game {} on court {court}: {reason:?}", game.number);
        }
    }
}

/// The first playable game on `court` after the skipped game `skipped`, logging
/// every skipped game passed over on the way, `skipped` itself included.
fn search_past_skipped_game(
    schedule: &Schedule,
    skipped: &uwh_common::uwhportal::schedule::Game,
    court: Option<&str>,
) -> NextGameFromSchedule {
    let Some(court) = court else {
        return NextGameFromSchedule::Unknown;
    };
    if let Some(reason) = skipped.skip_reason() {
        info!(
            "Skipping game {} on court {court}: {reason:?}",
            skipped.number
        );
    }
    let found = schedule.next_playable_game_on_court(court, skipped.start_time);
    log_skipped_games(
        schedule,
        court,
        skipped.start_time,
        found.map(|game| game.start_time),
    );
    match found {
        Some(game) => NextGameFromSchedule::Game(game.number.clone()),
        None => NextGameFromSchedule::CourtFinished,
    }
}

/// The game last played to a recorded result on this court — the anchor the
/// schedule search starts from — with the start time written down when it was
/// played (`None` if none was), used when the game is no longer in the schedule.
#[derive(Debug, Clone, Copy)]
struct Anchor<'a> {
    game: &'a GameNumber,
    remembered_start: Option<time::OffsetDateTime>,
}

/// Whether a Settings APPLY that leaves `chosen` as the next game records it as
/// picked by hand: only when it differs from the game the engine held when the
/// APPLY began. The page opens on the held game, so applying it unchanged keeps
/// the refbox's own automatic choice, which must still yield to a forfeit.
fn is_hand_pick(chosen: &GameNumber, held_before: Option<&GameNumber>) -> bool {
    held_before != Some(chosen)
}

/// Decide what a freshly-received schedule means for the upcoming game.
///
/// The refbox never invents a game: every answer here comes from the schedule or
/// from the operator. A game the portal marks skipped (forfeited or not played)
/// is stepped past by every automatic choice; only a hand pick keeps one. In
/// priority order:
///
/// 1. A startup restore re-selects the game the operator was on, unless that game
///    is in the schedule and skipped: then the first playable game on this court
///    after it is chosen instead, and none means the court is finished.
/// 2. The game the engine already holds wins over any search: the operator may
///    have picked a game out of order, and a refresh must not silently replace
///    that choice with the next game in schedule order.
///    - A game the operator picked by hand is kept even when it is skipped.
///    - Otherwise a held game that is in the schedule and skipped is stepped past,
///      as in rule 1.
///    - Otherwise (an automatic, playable hold) the held game is kept, unless the
///      search from the anchor finds a playable game that starts before it and
///      has not started yet: a forfeit undone on the portal comes back only
///      before its start.
/// 3. Otherwise search this court for the first playable game after the anchor —
///    the game last played to a recorded result. Nothing after it means the court
///    is finished, and that answer is the same however many times it is asked,
///    because nothing is consumed to produce it.
/// 4. With no anchor there is no safe automatic answer: a court the refbox holds
///    no record for is a fresh morning or a replacement box mid-day, and it
///    cannot tell them apart. Ask.
fn next_game_from_schedule(
    schedule: &Schedule,
    restore_num: Option<&GameNumber>,
    engine_next: Option<&GameNumber>,
    picked_by_hand: Option<&GameNumber>,
    last_played: Option<Anchor<'_>>,
    court: Option<&str>,
    now: time::OffsetDateTime,
) -> NextGameFromSchedule {
    // Prefer the schedule's own copy of the anchor's start time; fall back to the
    // one written down when it was played, so a game moved off this court since
    // does not blind the search.
    let anchor_start = last_played.as_ref().and_then(|anchor| {
        schedule
            .games
            .get(anchor.game)
            .map(|game| game.start_time)
            .or(anchor.remembered_start)
    });

    if let Some(num) = restore_num {
        if let Some(game) = schedule.games.get(num) {
            if game.skip_reason().is_some() {
                return search_past_skipped_game(schedule, game, court);
            }
        }
        return NextGameFromSchedule::Game(num.clone());
    }

    if let Some(num) = engine_next {
        if picked_by_hand == Some(num) {
            return NextGameFromSchedule::Game(num.clone());
        }
        let Some(held) = schedule.games.get(num) else {
            return NextGameFromSchedule::Game(num.clone());
        };
        if held.skip_reason().is_some() {
            return search_past_skipped_game(schedule, held, court);
        }
        let earlier = match (court, anchor_start) {
            (Some(court), Some(start)) => schedule
                .next_playable_game_on_court(court, start)
                .filter(|game| game.start_time < held.start_time && game.start_time > now),
            _ => None,
        };
        return match earlier {
            Some(game) => NextGameFromSchedule::Game(game.number.clone()),
            None => NextGameFromSchedule::Game(num.clone()),
        };
    }

    let Some(court) = court else {
        return NextGameFromSchedule::Unknown;
    };

    if !schedule.games.values().any(|game| game.court == court) {
        return NextGameFromSchedule::NothingScheduled;
    }

    if last_played.is_none() {
        return NextGameFromSchedule::NeedsPick;
    }

    match anchor_start {
        Some(start) => {
            let found = schedule.next_playable_game_on_court(court, start);
            log_skipped_games(schedule, court, start, found.map(|game| game.start_time));
            match found {
                Some(game) => NextGameFromSchedule::Game(game.number.clone()),
                None => NextGameFromSchedule::CourtFinished,
            }
        }
        // The anchor is not in this schedule and no start time was remembered for
        // it, so nothing can be judged. Not a guess, and not "finished".
        None => NextGameFromSchedule::Unknown,
    }
}

#[cfg(test)]
mod is_hand_pick_tests {
    use super::*;

    #[test]
    fn applying_the_held_game_unchanged_is_not_a_hand_pick() {
        assert!(!is_hand_pick(&"11".to_string(), Some(&"11".to_string())));
    }

    #[test]
    fn choosing_a_different_game_is_a_hand_pick() {
        assert!(is_hand_pick(&"12".to_string(), Some(&"11".to_string())));
    }

    #[test]
    fn choosing_a_game_when_none_was_held_is_a_hand_pick() {
        assert!(is_hand_pick(&"11".to_string(), None));
    }
}

#[cfg(test)]
mod refresh_next_game_tests {
    use super::*;
    use uwh_common::uwhportal::schedule::{
        Game, GameList, GameScore, GameScoreSide, ScheduledTeam,
    };

    /// The anchor argument: `game` last played, with an optional remembered start.
    fn anchor(
        game: &GameNumber,
        remembered_start: Option<time::OffsetDateTime>,
    ) -> Option<Anchor<'_>> {
        Some(Anchor {
            game,
            remembered_start,
        })
    }

    /// A fixed "now", before every game in these schedules starts.
    const NOW: time::OffsetDateTime = time::macros::datetime!(2026-08-05 08:00 UTC);

    /// `game_at`, with the dark team marked as having forfeited.
    fn forfeited_game_at(number: &str, court: &str, start: time::OffsetDateTime) -> Game {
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

    /// One court holding games 9 (09:00), 11 (10:00) and 13 (11:00); the games
    /// named in `forfeited` are marked forfeited.
    fn one_court_schedule(forfeited: &[&str]) -> Schedule {
        let mut schedule = two_court_schedule();
        schedule.games.clear();
        for (number, start) in [
            ("9", time::macros::datetime!(2026-08-05 09:00 UTC)),
            ("11", time::macros::datetime!(2026-08-05 10:00 UTC)),
            ("13", time::macros::datetime!(2026-08-05 11:00 UTC)),
        ] {
            let game = if forfeited.contains(&number) {
                forfeited_game_at(number, "Court 1", start)
            } else {
                game_at(number, "Court 1", start)
            };
            schedule.games.insert(number.to_string(), game);
        }
        schedule
    }

    fn num(n: &str) -> GameNumber {
        n.to_string()
    }

    #[test]
    fn held_auto_pick_yields_to_forfeit() {
        let schedule = one_court_schedule(&["11"]);
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                None,
                Some(&num("11")),
                None,
                anchor(&num("9"), None),
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::Game(num("13"))
        );
    }

    #[test]
    fn hand_pick_is_kept_even_when_forfeited() {
        let schedule = one_court_schedule(&["11"]);
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                None,
                Some(&num("11")),
                Some(&num("11")),
                anchor(&num("9"), None),
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::Game(num("11"))
        );
    }

    #[test]
    fn all_remaining_forfeited_is_court_finished() {
        let schedule = one_court_schedule(&["11", "13"]);
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                None,
                Some(&num("11")),
                None,
                anchor(&num("9"), None),
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::CourtFinished
        );
    }

    #[test]
    fn unforfeited_game_returns_only_before_its_start() {
        // The engine moved on to 13 while 11 was forfeited; the portal has since
        // undone the forfeit. 11 comes back only while it has not started.
        let schedule = one_court_schedule(&[]);
        let decide = |now| {
            next_game_from_schedule(
                &schedule,
                None,
                Some(&num("13")),
                None,
                anchor(&num("9"), None),
                Some("Court 1"),
                now,
            )
        };
        assert_eq!(
            decide(time::macros::datetime!(2026-08-05 09:30 UTC)),
            NextGameFromSchedule::Game(num("11"))
        );
        assert_eq!(
            decide(time::macros::datetime!(2026-08-05 10:30 UTC)),
            NextGameFromSchedule::Game(num("13"))
        );
    }

    #[test]
    fn restored_game_that_is_forfeited_is_skipped() {
        let schedule = one_court_schedule(&["11"]);
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                Some(&num("11")),
                None,
                None,
                None,
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::Game(num("13"))
        );
    }

    #[test]
    fn held_playable_game_is_kept_with_no_earlier_candidate() {
        let schedule = one_court_schedule(&[]);
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                None,
                Some(&num("13")),
                None,
                anchor(&num("11"), None),
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::Game(num("13"))
        );
    }

    fn game_at(number: &str, court: &str, start: time::OffsetDateTime) -> Game {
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

    /// Two courts, alternating: court 1 holds games 9 and 11, court 2 holds 10 and 12.
    fn two_court_schedule() -> Schedule {
        let mut games = GameList::new();
        for (number, court, start) in [
            (
                "9",
                "Court 1",
                time::macros::datetime!(2026-08-05 09:00 UTC),
            ),
            (
                "10",
                "Court 2",
                time::macros::datetime!(2026-08-05 09:00 UTC),
            ),
            (
                "11",
                "Court 1",
                time::macros::datetime!(2026-08-05 10:00 UTC),
            ),
            (
                "12",
                "Court 2",
                time::macros::datetime!(2026-08-05 10:00 UTC),
            ),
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
    fn a_restored_game_number_wins() {
        let schedule = two_court_schedule();
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                Some(&"12".to_string()),
                None,
                None,
                None,
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::Game("12".to_string())
        );
    }

    #[test]
    fn the_operators_out_of_order_pick_survives_a_refresh() {
        // The operator finished game 9 and picked game 12 by hand. A refresh must
        // re-resolve THAT game, not replace it with game 11.
        let schedule = two_court_schedule();
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                None,
                Some(&"12".to_string()),
                Some(&"12".to_string()),
                anchor(&"9".to_string(), None),
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::Game("12".to_string())
        );
    }

    #[test]
    fn the_anchor_finds_the_next_game_on_this_court() {
        // Game 10 starts at the same moment on the other court and must be ignored.
        let schedule = two_court_schedule();
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                None,
                None,
                None,
                anchor(&"9".to_string(), None),
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::Game("11".to_string())
        );
    }

    #[test]
    fn nothing_after_the_anchor_is_a_finished_court() {
        let schedule = two_court_schedule();
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                None,
                None,
                None,
                anchor(&"11".to_string(), None),
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::CourtFinished
        );
    }

    #[test]
    fn a_consumed_restore_still_answers_finished() {
        // Scenario 4's Critical, as the two calls the call site actually makes.
        // First refresh: the restored game 11 is re-selected, and the one-shot is
        // spent doing it. Second refresh, after game 11 has been played: the
        // restore is gone and the engine holds no next game, which is exactly the
        // state the old code fell into — and it answered with the earliest game on
        // the court. The anchor must carry the answer instead.
        let schedule = two_court_schedule();
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                Some(&"11".to_string()),
                None,
                None,
                None,
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::Game("11".to_string())
        );
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                None,
                None,
                None,
                anchor(&"11".to_string(), None),
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::CourtFinished
        );
    }

    #[test]
    fn no_anchor_asks_the_operator_rather_than_offering_the_earliest_game() {
        // Supersedes decision 9. A replacement box brought out mid-day has no
        // anchor and would have been confidently offered game 9, played hours ago.
        let schedule = two_court_schedule();
        assert_eq!(
            next_game_from_schedule(&schedule, None, None, None, None, Some("Court 1"), NOW),
            NextGameFromSchedule::NeedsPick
        );
    }

    #[test]
    fn a_court_with_no_games_is_not_a_finished_court() {
        let schedule = two_court_schedule();
        assert_eq!(
            next_game_from_schedule(&schedule, None, None, None, None, Some("Court 7"), NOW),
            NextGameFromSchedule::NothingScheduled
        );
    }

    #[test]
    fn a_game_added_to_a_finished_court_is_found_by_the_next_search() {
        let mut schedule = two_court_schedule();
        schedule.games.insert(
            "13".to_string(),
            game_at(
                "13",
                "Court 1",
                time::macros::datetime!(2026-08-05 11:00 UTC),
            ),
        );
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                None,
                None,
                None,
                anchor(&"11".to_string(), None),
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::Game("13".to_string())
        );
    }

    #[test]
    fn a_removed_anchor_still_searches_from_its_remembered_start_time() {
        // The anchor game was moved to another court. Its number is gone from the
        // schedule, but its start time was written down, so the search still
        // answers what is genuinely next here.
        let schedule = two_court_schedule();
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                None,
                None,
                None,
                anchor(
                    &"absent".to_string(),
                    Some(time::macros::datetime!(2026-08-05 09:00 UTC)),
                ),
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::Game("11".to_string())
        );
    }

    #[test]
    fn the_schedules_copy_of_the_anchor_start_beats_the_remembered_one() {
        // The anchor is in this schedule, so ITS start time (09:00) sets the search
        // window. A remembered 10:00 must not win: it would look straight past game
        // 11 and park a court that still has a game to play.
        let schedule = two_court_schedule();
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                None,
                None,
                None,
                anchor(
                    &"9".to_string(),
                    Some(time::macros::datetime!(2026-08-05 10:00 UTC)),
                ),
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::Game("11".to_string())
        );
    }

    #[test]
    fn an_unjudgeable_anchor_is_unknown_never_a_guess() {
        let schedule = two_court_schedule();
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                None,
                None,
                None,
                anchor(&"absent".to_string(), None),
                Some("Court 1"),
                NOW,
            ),
            NextGameFromSchedule::Unknown
        );
    }

    #[test]
    fn no_court_selected_is_unknown() {
        let schedule = two_court_schedule();
        assert_eq!(
            next_game_from_schedule(
                &schedule,
                None,
                None,
                None,
                anchor(&"9".to_string(), None),
                None,
                NOW,
            ),
            NextGameFromSchedule::Unknown
        );
    }
}

#[cfg(test)]
mod link_note_game_tests {
    use super::{GameConfig, LinkNoteGame, link_note_game};
    use crate::tournament_manager::{NextGameInfo, TournamentManager};
    use std::time::Duration;
    use uwh_common::game_snapshot::GamePeriod;

    /// The defensive branch, exercised directly. Writing anything when the engine
    /// knows nothing is what cost us twice — first a guessed `"1"` that made a
    /// finished court replay the day, then a blank that erased a mid-event
    /// operator's resume point.
    ///
    /// **Production cannot currently reach this**, and this test does not pretend
    /// otherwise: it builds an *unlinked* engine, while the only caller
    /// (`persist_link_session`) runs solely when `uses_remote()` is true, and
    /// linkage is held in step with the source by `commit_source`. A linked engine
    /// refuses arithmetic outright, so the blank arm above always wins — which is
    /// what `a_linked_engine_records_the_finished_state_not_ignorance` pins down.
    /// The branch is kept as a net: if linkage and source ever drift, the failure
    /// it prevents is a whole day of results re-posted.
    #[test]
    fn an_unlinked_engine_with_a_guess_is_ignorance_not_knowledge() {
        let tm = TournamentManager::new(GameConfig::default());

        // What the engine offers here is the arithmetic guess `game_number + 1`,
        // not a scheduled game — ignorance wearing the shape of an answer.
        assert_eq!(tm.next_game_number(), "1");

        assert_eq!(link_note_game(&tm), LinkNoteGame::Unknown);
    }

    /// The invariant that makes the branch above unreachable, asserted rather than
    /// assumed: a schedule-linked engine with no next game names none, so the note
    /// records the finished court as knowledge instead of declining to write.
    #[test]
    fn a_linked_engine_records_the_finished_state_not_ignorance() {
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_game_number("3");
        tm.set_schedule_linked(true);

        assert_eq!(
            tm.next_game_number(),
            "",
            "a linked engine must not answer with arithmetic"
        );
        assert_eq!(link_note_game(&tm), LinkNoteGame::Write(None));
    }

    /// A finished court is *knowledge*, and must be recorded as "no game" —
    /// which is what brings the refbox back into the finished state.
    #[test]
    fn a_finished_court_records_no_game() {
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_game_number("3");
        tm.set_no_next_game();

        assert_eq!(link_note_game(&tm), LinkNoteGame::Write(None));
    }

    #[test]
    fn a_scheduled_next_game_is_recorded() {
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_next_game(NextGameInfo {
            number: "11".to_string(),
            timing: None,
            start_time: None,
        });

        assert_eq!(
            link_note_game(&tm),
            LinkNoteGame::Write(Some("11".to_string()))
        );
    }

    #[test]
    fn a_game_in_progress_records_that_game() {
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_game_number("7");
        tm.set_period_and_game_clock_time(GamePeriod::FirstHalf, Duration::from_secs(60));

        assert_eq!(
            link_note_game(&tm),
            LinkNoteGame::Write(Some("7".to_string()))
        );
    }

    #[test]
    fn a_linked_engine_seeded_with_a_remembered_game_reports_it() {
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_schedule_linked(true);
        // What startup does with a note that holds a current game, before any
        // schedule has arrived: timing and start time are unknown and stay unknown.
        tm.set_next_game(NextGameInfo {
            number: "11".to_string(),
            timing: None,
            start_time: None,
        });
        assert_eq!(tm.next_game_number(), "11");
        assert_eq!(
            link_note_game(&tm),
            LinkNoteGame::Write(Some("11".to_string()))
        );
    }

    #[test]
    fn a_linked_engine_with_nothing_seeded_reports_no_game() {
        // The finished-court note: an anchor, no current game, nothing seeded.
        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_schedule_linked(true);
        assert_eq!(tm.next_game_number(), "");
        assert_eq!(link_note_game(&tm), LinkNoteGame::Write(None));
    }
}

#[cfg(test)]
mod manual_game_number_tests {
    use super::*;

    /// An engine linked to a site's schedule, with `next` named as the next game.
    /// The games are short and end level, so a test can play one out.
    fn linked_engine(next: &str) -> TournamentManager {
        let mut tm = TournamentManager::new(GameConfig {
            half_play_duration: Duration::from_secs(10),
            half_time_duration: Duration::from_secs(3),
            nominal_break: Duration::from_secs(180),
            overtime_allowed: false,
            sudden_death_allowed: false,
            ..Default::default()
        });
        tm.set_schedule_linked(true);
        tm.set_next_game(NextGameInfo {
            number: next.to_string(),
            timing: None,
            start_time: None,
        });
        tm
    }

    /// Run the clock on from `start`, a second at a time, until the game ends.
    fn play_out(tm: &mut TournamentManager, start: Instant) {
        for secs in 1..=60 {
            tm.update(start + Duration::from_secs(secs)).unwrap();
            if tm.current_period() == GamePeriod::BetweenGames {
                return;
            }
        }
        panic!("the game did not end");
    }

    #[test]
    fn a_blank_number_is_filled_from_the_one_in_use() {
        assert_eq!(staged_or_live_number("", "12"), "12");
        assert_eq!(staged_or_live_number("15", "12"), "15");
    }

    #[test]
    fn a_number_typed_while_switching_is_the_next_game() {
        let mut tm = linked_engine("5");
        let now = Instant::now();
        tm.reset_to_manual_break(now);
        use_manual_number(&mut tm, "12");

        assert_eq!(tm.next_game_number(), "12");
        assert!(tm.clock_is_running());
        assert_eq!(tm.game_clock_time(now), Some(Duration::from_secs(180)));

        tm.update(now + Duration::from_secs(180)).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
        assert_eq!(tm.game_number(), "12");
        assert_eq!(live_game_number(&tm), "12");
    }

    #[test]
    fn nothing_typed_leaves_game_one_next() {
        let mut tm = linked_engine("5");
        tm.reset_to_manual_break(Instant::now());
        use_manual_number(&mut tm, "");

        assert_eq!(tm.next_game_number(), "1");
    }

    #[test]
    fn courts_step_on_from_the_typed_number() {
        let mut tm = linked_engine("5");
        tm.set_game_number_step(3);
        let now = Instant::now();
        tm.reset_to_manual_break(now);
        use_manual_number(&mut tm, "12");

        let start = now + Duration::from_secs(180);
        tm.update(start).unwrap();
        assert_eq!(tm.game_number(), "12");
        play_out(&mut tm, start);

        assert_eq!(tm.next_game_number(), "15");
    }

    #[test]
    fn keep_game_renames_the_running_game() {
        let mut tm = linked_engine("11");
        tm.start_play_now(Instant::now()).unwrap();
        tm.clear_portal_next_game();
        use_manual_number(&mut tm, "12");

        assert_eq!(tm.game_number(), "12");
        assert_eq!(live_game_number(&tm), "12");
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
        assert!(tm.clock_is_running());
    }

    #[test]
    fn keep_game_with_nothing_typed_keeps_the_number() {
        let mut tm = linked_engine("G27");
        tm.start_play_now(Instant::now()).unwrap();
        tm.clear_portal_next_game();
        use_manual_number(&mut tm, "");

        assert_eq!(tm.game_number(), "G27");
    }

    /// The running game can end by itself while the KEEP GAME question is up.
    #[test]
    fn a_game_that_ended_first_gives_the_number_to_the_next_game() {
        let mut tm = linked_engine("11");
        let now = Instant::now();
        tm.start_play_now(now).unwrap();
        play_out(&mut tm, now);
        tm.clear_portal_next_game();
        use_manual_number(&mut tm, "12");

        assert_eq!(tm.game_number(), "11", "the finished game keeps its number");
        assert_eq!(live_game_number(&tm), "12");
    }
}

#[cfg(test)]
mod anchor_tests {
    use super::anchor_after_game_end;
    use time::macros::datetime;

    #[test]
    fn a_recorded_result_advances_the_anchor() {
        let start = datetime!(2026-08-17 14:00:00 UTC);
        let got = anchor_after_game_end(
            Some(&"6".to_string()),
            &"6".to_string(),
            Some(start),
            (None, None),
        );
        assert_eq!(got, (Some("6".to_string()), Some(start)));
    }

    #[test]
    fn an_abandoned_game_leaves_the_anchor_alone() {
        // No result was recorded, so as far as the tournament is concerned the
        // game has not happened. Re-offering it costs seconds; skipping it loses
        // the result and only surfaces at reconciliation.
        let prev_start = datetime!(2026-08-17 13:00:00 UTC);
        let current = (Some("5".to_string()), Some(prev_start));
        let got = anchor_after_game_end(
            None,
            &"6".to_string(),
            Some(datetime!(2026-08-17 14:00:00 UTC)),
            current.clone(),
        );
        assert_eq!(got, current);
    }

    #[test]
    fn a_result_recorded_for_a_different_game_leaves_the_anchor_alone() {
        let prev_start = datetime!(2026-08-17 13:00:00 UTC);
        let current = (Some("5".to_string()), Some(prev_start));
        let got = anchor_after_game_end(
            Some(&"5".to_string()),
            &"6".to_string(),
            Some(datetime!(2026-08-17 14:00:00 UTC)),
            current.clone(),
        );
        assert_eq!(got, current);
    }

    #[test]
    fn an_unscheduled_game_still_advances_the_number() {
        // A game the schedule does not know still counts as played. The search
        // then falls back to looking the anchor's time up, and answers Unknown if
        // it cannot — never a guess.
        let got =
            anchor_after_game_end(Some(&"6".to_string()), &"6".to_string(), None, (None, None));
        assert_eq!(got, (Some("6".to_string()), None));
    }
}

/// Fallback re-poll delay for the time updater when the clock is running but
/// the game state has no concrete next-update instant. This happens only in
/// degenerate zero-duration timing rules (e.g. the portal "FINALS" rule, whose
/// pre-overtime break is zero, producing a zero-length score-confirm pause).
/// Re-polling soon lets the state machine advance; it must never panic.
const UPDATER_NO_NEXT_TIME_FALLBACK: Duration = Duration::from_millis(100);

/// First delay before the clock updater retries a tick that failed.
const UPDATER_RETRY_BASE: Duration = Duration::from_millis(100);

/// Ceiling on the retry delay. A persistent fault therefore re-polls at most once a
/// second, which bounds how often it can write to the log without ever silencing it.
const UPDATER_RETRY_MAX: Duration = Duration::from_secs(1);

/// Delay before the clock updater retries after a failed tick: doubles per consecutive
/// failure from [`UPDATER_RETRY_BASE`], capped at [`UPDATER_RETRY_MAX`].
fn updater_retry_delay(consecutive_failures: u32) -> Duration {
    // 16 doublings of 100ms already far exceeds the cap; clamping the shift keeps the
    // multiply in range for any failure count.
    let shift = consecutive_failures.min(16);
    UPDATER_RETRY_BASE
        .saturating_mul(1u32 << shift)
        .min(UPDATER_RETRY_MAX)
}

/// Least time between full failure reports from the clock updater.
///
/// Only *repeat* reports are held back by this. The first failure of a run is always
/// reported immediately, and a held-back failure is never lost — the next report says
/// how many there were.
const UPDATER_REPORT_INTERVAL: Duration = Duration::from_secs(60);

/// How long after a failure a further failure still counts as the same fault.
///
/// This is why the back-off works on the fault this change exists to survive. That fault
/// *alternates* — a zero-length period fails at each period change and succeeds in
/// between — so a counter reset by any single success treats every failure as the first
/// one, never backs off, and logs at full rate forever. Elapsed time since the last
/// failure is the honest measure of "is this still the same problem", so that is what is
/// used, and success is not an input at all.
const UPDATER_FAULT_RUN_WINDOW: Duration = Duration::from_secs(60);

/// What the updater should do about a failure it has just recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FailureAction {
    /// How long to wait before ticking again.
    retry_after: Duration,
    /// Whether to write a full report, and how many failures went unreported since the
    /// last one. `None` means this failure was counted but not reported.
    report: Option<u32>,
}

/// The clock updater's failure policy: how fast to retry, and how often to report.
///
/// Extracted from the loop so it can be tested. Every previous attempt at this logic was
/// reasoned rather than verified, and each one was wrong in a new way — the retry rule,
/// the back-off reset and the log gating each had to be fixed after review.
#[derive(Debug, Default)]
struct UpdaterFailures {
    /// Failures in the current run, used only to size the back-off.
    consecutive: u32,
    last_failure: Option<Instant>,
    last_report: Option<Instant>,
    /// Failures counted since the last full report.
    unreported: u32,
}

impl UpdaterFailures {
    /// Record a failure at `now` and decide what to do about it.
    fn record(&mut self, now: Instant) -> FailureAction {
        let same_run = self
            .last_failure
            .is_some_and(|last| now.duration_since(last) < UPDATER_FAULT_RUN_WINDOW);
        if same_run {
            self.consecutive = self.consecutive.saturating_add(1);
        } else {
            self.consecutive = 0;
            // A new fault: report it in full straight away rather than holding it back
            // behind the previous fault's interval.
            self.last_report = None;
        }
        self.last_failure = Some(now);

        let due = self
            .last_report
            .is_none_or(|last| now.duration_since(last) >= UPDATER_REPORT_INTERVAL);
        let report = if due {
            self.last_report = Some(now);
            let held_back = self.unreported;
            self.unreported = 0;
            Some(held_back)
        } else {
            self.unreported = self.unreported.saturating_add(1);
            None
        };

        FailureAction {
            retry_after: updater_retry_delay(self.consecutive),
            report,
        }
    }
}

/// The clock a TIME EDIT +/- tap changes, and whether it may use the long maximum.
/// `timeout` picks the timeout clock, which is `None` once the timeout has ended
/// while the screen was open: then there is nothing to change.
fn time_edit_target<'a>(
    game_dur: &'a mut Duration,
    timeout_dur: &'a mut Option<Duration>,
    timeout: bool,
) -> Option<(&'a mut Duration, bool)> {
    if timeout {
        timeout_dur.as_mut().map(|t| (t, false))
    } else {
        Some((game_dur, true))
    }
}

/// The cap, in whole seconds, on a TIME EDIT "+" tap: only an edit of the timeout's clock
/// while a team timeout runs is capped, at the team timeout length. A ref timeout, a
/// penalty shot and the game clock are never capped.
fn team_timeout_edit_limit(
    editing_timeout: bool,
    in_team_timeout: bool,
    length: Duration,
) -> Option<u64> {
    (editing_timeout && in_team_timeout).then_some(length.as_secs())
}

/// The time after a +/- tap of `secs` seconds on `current`. A "+" stops at `max`; a "-"
/// stops just above zero and is never capped. With `cap_secs` (a team timeout's
/// configured length), a "+" whose result would be over that many whole seconds stops
/// at exactly that length instead, and never lowers a value already above it. Whole
/// seconds because TIME EDIT shows `as_secs()` (rounded down): with a 60 s length, a
/// value showing "1:00" (such as 60.4 s) is allowed as it is.
fn changed_time(
    current: Duration,
    increase: bool,
    secs: u64,
    max: Duration,
    cap_secs: Option<u64>,
) -> Duration {
    if increase {
        let raised = min(max, current.saturating_add(Duration::from_secs(secs)));
        match cap_secs {
            Some(limit) if raised.as_secs() > limit => {
                std::cmp::max(current, Duration::from_secs(limit))
            }
            _ => raised,
        }
    } else {
        std::cmp::max(
            current.saturating_sub(Duration::from_secs(secs)),
            Duration::from_micros(1),
        )
    }
}

/// Take the screen tag off `message`, now that the app is on a screen of kind
/// `now_on`. An untagged message comes back unchanged. A tap drawn on a screen of
/// the same kind comes back without its tag. A tap drawn on a screen of a different
/// kind has outlived its screen: it is dropped (`None`) unless it is one that must
/// never be lost (see `Message::may_drop_when_late`). Pure: the caller logs.
fn untag(message: Message, now_on: ScreenKind) -> Option<Message> {
    match message {
        Message::Tap { screen, message } => {
            if screen == now_on || !message.may_drop_when_late() {
                Some(*message)
            } else {
                None
            }
        }
        other => Some(other),
    }
}

/// Operator taps whose handlers read the game clock at `Instant::now()` and cannot
/// cope when it has no reading: they unwrap `generate_snapshot`, `game_clock_time`,
/// `stop_clock`, a timeout start, or a warning/foul add. A countdown that has passed
/// 0:00 has no reading until the clock updater moves the game on, a gap of a few
/// milliseconds, and a tap landing in it used to crash the app (F1, PO 2026-11-25).
/// A new tap that reads the clock this way belongs on this list. Background messages
/// (portal replies, clock ticks, the buzzer button, timers) never do: dropping one
/// would lose data or leave the buzzer sounding.
fn tap_reads_the_live_clock(message: &Message) -> bool {
    matches!(
        message,
        Message::TeamTimeout(..)
            | Message::RefTimeout(_)
            | Message::PenaltyShot(_)
            | Message::EndTimeout
            | Message::CancelTimeout
            | Message::EditTime
            | Message::StartPlayNow
            | Message::StopClock
            | Message::AddNewScore(_)
            | Message::AddScoreComplete { .. }
            | Message::ScoreEditComplete { .. }
            | Message::PenaltyOverviewComplete { .. }
            | Message::WarningOverviewComplete { .. }
            | Message::FoulOverviewComplete { .. }
            | Message::WarningEditComplete { .. }
            | Message::FoulEditComplete { .. }
            | Message::ConfirmationSelected(_)
    )
}

/// True when `message` is a tap that reads the live clock and a running countdown has
/// no reading at `now`: the game clock, or a team timeout's or rugby penalty shot's own
/// clock, ran past 0:00 and the engine has not moved on yet. The PO's ruling is to
/// ignore such a tap, as if it came a moment late; the operator taps again if it is
/// still wanted.
fn tap_lands_in_the_zero_gap(message: &Message, tm: &TournamentManager, now: Instant) -> bool {
    tap_reads_the_live_clock(message)
        && (tm.game_clock_time(now).is_none()
            || (tm.timeout_is_active() && tm.timeout_clock_time(now).is_none()))
}

/// How soon after a GOAL tap a second tap for the same colour counts as the same
/// press (PO, 2026-11-27). A goal for the other colour inside it always counts.
const GOAL_REPEAT_WINDOW: Duration = Duration::from_secs(1);

/// Records a GOAL tap for `color` at `now` in `last` (each colour's last tap, counted
/// or not) and returns true when it is a double tap or a touchscreen double-register:
/// that colour's previous tap was less than [`GOAL_REPEAT_WINDOW`] ago. Timed on the
/// monotonic clock, never the game clock.
fn goal_tap_is_a_repeat(
    last: &mut BlackWhiteBundle<Option<Instant>>,
    color: Color,
    now: Instant,
) -> bool {
    let repeat = last[color]
        .is_some_and(|previous| now.saturating_duration_since(previous) < GOAL_REPEAT_WINDOW);
    last[color] = Some(now);
    repeat
}

/// What a goal entered on the add-goal page is to the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GoalKind {
    /// Added while the score is being confirmed.
    InConfirm,
    /// Ends sudden death, and opens the score-confirmation window.
    DecidesSuddenDeath,
    InPlay,
}

/// `confirming` is tested first: in sudden death both hold, and `add_deciding_goal` ignores a
/// goal while the window is open.
fn goal_kind(confirming: bool, period: GamePeriod) -> GoalKind {
    if confirming {
        GoalKind::InConfirm
    } else if period == GamePeriod::SuddenDeath {
        GoalKind::DecidesSuddenDeath
    } else {
        GoalKind::InPlay
    }
}

/// Whether a tap on the confirm button still means what the operator saw. The score can change
/// between the button being drawn and the tap landing; the page then shows its new label and
/// waits for another tap.
fn confirm_tap_matches(tie: bool, scores: BlackWhiteBundle<u8>) -> bool {
    tie != scores.are_not_equal()
}

/// Where APPLY or CANCEL on the add-goal page goes. Opened from the score-confirmation page
/// (`confirming`), back there while the window is still open. Opened during play, the main
/// page, unless the goal decided sudden death and so opened the window itself.
fn page_after_add_goal(
    confirming: bool,
    decided_sudden_death: bool,
    window_open: bool,
) -> AppState {
    if decided_sudden_death || (confirming && window_open) {
        AppState::ConfirmScores
    } else {
        AppState::MainPage
    }
}

#[cfg(test)]
mod page_after_add_goal_tests {
    use super::*;

    #[test]
    fn page_after_add_goal_table() {
        // (confirming, decided sudden death, window open, goes to the confirm page)
        let table = [
            // Opened from the confirm page: back there while there is a score to confirm.
            (true, false, true, true),
            (true, false, false, false),
            // Opened during play: the main page, even if the window has opened since.
            (false, false, false, false),
            (false, false, true, false),
            // The goal that decides sudden death opens the confirm page itself.
            (false, true, true, true),
        ];
        for (confirming, decided_sudden_death, window_open, confirm_page) in table {
            let page = page_after_add_goal(confirming, decided_sudden_death, window_open);
            let expected = if confirm_page {
                matches!(page, AppState::ConfirmScores)
            } else {
                matches!(page, AppState::MainPage)
            };
            assert!(
                expected,
                "confirming {confirming}, decided {decided_sudden_death}, \
                 window open {window_open}: {page:?}"
            );
        }
    }
}

#[cfg(test)]
mod confirm_page_tests {
    use super::*;

    /// A goal from the confirm page is added inside the open window, in sudden death too:
    /// there the window is already open, so the engine would ignore a second deciding goal.
    #[test]
    fn goal_kind_table() {
        for (confirming, period, kind) in [
            (true, GamePeriod::SuddenDeath, GoalKind::InConfirm),
            (true, GamePeriod::SecondHalf, GoalKind::InConfirm),
            (false, GamePeriod::SuddenDeath, GoalKind::DecidesSuddenDeath),
            (false, GamePeriod::SecondHalf, GoalKind::InPlay),
            (false, GamePeriod::BetweenGames, GoalKind::InPlay),
        ] {
            assert_eq!(goal_kind(confirming, period), kind, "{confirming} {period}");
        }
    }

    #[test]
    fn a_confirm_tap_counts_only_for_the_label_it_was_drawn_with() {
        let level = BlackWhiteBundle { black: 3, white: 3 };
        for decided in [
            BlackWhiteBundle { black: 4, white: 3 },
            BlackWhiteBundle { black: 3, white: 4 },
        ] {
            assert!(confirm_tap_matches(false, decided));
            assert!(!confirm_tap_matches(true, decided));
        }
        assert!(confirm_tap_matches(true, level));
        assert!(!confirm_tap_matches(false, level));
    }
}

#[cfg(test)]
mod goal_repeat_tests {
    use super::*;

    use Color::{Black, White};

    /// Feeds `taps` (colour, milliseconds after the first) through the same call the
    /// `AddNewScore` arm makes, from a fresh start, and returns which were repeats.
    fn repeats(taps: &[(Color, u64)]) -> Vec<bool> {
        let t0 = Instant::now();
        let mut last = BlackWhiteBundle::default();
        taps.iter()
            .map(|&(color, ms)| {
                goal_tap_is_a_repeat(&mut last, color, t0 + Duration::from_millis(ms))
            })
            .collect()
    }

    #[test]
    fn goal_tap_repeat_window() {
        // First tap of a session: counts.
        assert_eq!(repeats(&[(Black, 0)]), vec![false]);
        // Same colour, 50 ms later (touch double-register): dropped.
        assert_eq!(repeats(&[(Black, 0), (Black, 50)]), vec![false, true]);
        // The window is under one second: 999 ms is dropped, 1000 ms counts.
        assert_eq!(repeats(&[(Black, 0), (Black, 999)]), vec![false, true]);
        assert_eq!(repeats(&[(Black, 0), (Black, 1000)]), vec![false, false]);
        assert_eq!(repeats(&[(Black, 0), (Black, 1100)]), vec![false, false]);
        // Other colour, 300 ms later: counts.
        assert_eq!(repeats(&[(Black, 0), (White, 300)]), vec![false, false]);
    }

    /// The window runs from the last tap of that colour, counted or not: a triple tap at
    /// 0, 0.6 and 1.2 s is one goal.
    #[test]
    fn goal_tap_window_runs_from_the_last_tap() {
        assert_eq!(
            repeats(&[(White, 0), (White, 600), (White, 1200)]),
            vec![false, true, true]
        );
    }

    /// Each colour keeps its own window: a White goal in between does not reopen Black's,
    /// so Black's double tap is still dropped.
    #[test]
    fn goal_tap_window_is_kept_per_colour() {
        assert_eq!(
            repeats(&[(Black, 0), (White, 300), (Black, 500)]),
            vec![false, false, true]
        );
    }
}

/// What a finished 3-second revive hold did to the engine.
#[derive(Debug, PartialEq)]
enum ReviveResult {
    /// Reviving no longer applies (the half ended, or a timeout started, during the hold).
    Refused,
    /// The timeout was given back. The snapshot is `None` when the hold ended in the gap
    /// just after 0:00; the next clock tick redraws the screen.
    Revived(Option<Box<GameSnapshot>>),
}

/// The engine side of a finished revive hold. The hold is a timer, not a tap, so the
/// zero-gap gate leaves it alone and this must not assume the clock has a reading.
fn revive_at(tm: &mut TournamentManager, color: Color, now: Instant) -> ReviveResult {
    if tm.revive_team_timeout(color).is_err() {
        return ReviveResult::Refused;
    }
    ReviveResult::Revived(tm.generate_snapshot(now).map(Box::new))
}

#[cfg(test)]
mod zero_gap_gate_tests {
    use super::*;
    use crate::tournament_manager::TournamentManagerError;

    /// One value of every message `tap_reads_the_live_clock` must catch.
    fn clock_taps() -> Vec<Message> {
        vec![
            Message::TeamTimeout(Color::Black, false),
            Message::RefTimeout(false),
            Message::PenaltyShot(false),
            Message::EndTimeout,
            Message::CancelTimeout,
            Message::EditTime,
            Message::StartPlayNow,
            Message::StopClock,
            Message::AddNewScore(Color::White),
            Message::AddScoreComplete { canceled: false },
            Message::ScoreEditComplete { canceled: false },
            Message::PenaltyOverviewComplete { canceled: false },
            Message::WarningOverviewComplete { canceled: false },
            Message::FoulOverviewComplete { canceled: false },
            Message::WarningEditComplete {
                canceled: false,
                deleted: false,
                ret_to_overview: false,
            },
            Message::FoulEditComplete {
                canceled: false,
                deleted: false,
                ret_to_overview: false,
            },
            Message::ConfirmationSelected(ConfirmationOption::KeepGameAndApply),
        ]
    }

    /// A first half started at `t0`, its clock counting down. The receiver is
    /// returned so the engine's clock-running signal has somewhere to go.
    fn running_half(t0: Instant) -> (TournamentManager, watch::Receiver<bool>) {
        let mut tm = TournamentManager::new(GameConfig::default());
        let rx = tm.get_start_stop_rx();
        tm.start_play_now(t0).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::FirstHalf);
        assert!(tm.game_clock_running());
        (tm, rx)
    }

    /// A moment after the half's countdown passed 0:00, before any update.
    fn just_past_zero(t0: Instant) -> Instant {
        t0 + GameConfig::default().half_play_duration + Duration::from_millis(3)
    }

    #[test]
    fn a_clock_tap_after_zero_is_ignored() {
        let t0 = Instant::now();
        let (tm, _rx) = running_half(t0);
        assert!(tap_lands_in_the_zero_gap(
            &Message::RefTimeout(false),
            &tm,
            just_past_zero(t0)
        ));
    }

    #[test]
    fn a_clock_tap_before_zero_goes_through() {
        let t0 = Instant::now();
        let (tm, _rx) = running_half(t0);
        let before = t0 + GameConfig::default().half_play_duration - Duration::from_millis(500);
        assert!(!tap_lands_in_the_zero_gap(
            &Message::RefTimeout(false),
            &tm,
            before
        ));
    }

    #[test]
    fn a_clock_tap_on_a_stopped_clock_goes_through() {
        let tm = TournamentManager::new(GameConfig::default());
        let later = Instant::now() + Duration::from_secs(24 * 60 * 60);
        for message in clock_taps() {
            assert!(
                !tap_lands_in_the_zero_gap(&message, &tm, later),
                "{message:?}"
            );
        }
    }

    #[test]
    fn a_clock_tap_in_the_confirm_pause_goes_through() {
        let t0 = Instant::now();
        let (mut tm, _rx) = running_half(t0);
        // The confirm pause only opens in a second half: play through half time.
        let config = GameConfig::default();
        let one_ms = Duration::from_millis(1);
        tm.update(t0 + config.half_play_duration + one_ms).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::HalfTime);
        let t2 = t0 + config.half_play_duration + config.half_time_duration + one_ms;
        tm.update(t2 + one_ms).unwrap();
        assert_eq!(tm.current_period(), GamePeriod::SecondHalf);
        tm.pause_for_confirm(t2 + Duration::from_secs(1)).unwrap();
        for message in clock_taps() {
            assert!(
                !tap_lands_in_the_zero_gap(&message, &tm, just_past_zero(t2)),
                "{message:?}"
            );
        }
    }

    #[test]
    fn background_messages_are_never_ignored() {
        let t0 = Instant::now();
        let (tm, _rx) = running_half(t0);
        let background = [
            Message::NewSnapshot(TickUpdate {
                snapshot: GameSnapshot::default(),
                caught_up: None,
            }),
            Message::AutoConfirmScores(TickUpdate {
                snapshot: GameSnapshot::default(),
                caught_up: None,
            }),
            Message::AlarmPressed,
            Message::AlarmReleased,
            Message::SpacebarPressed,
            Message::SpacebarReleased,
            Message::AlarmDelayElapsed(0),
            Message::TimeoutReviveHoldElapsed(0, Color::Black),
            Message::PortalUiTick,
            Message::PortalRefreshFinished,
            Message::EventListFailed { unreachable: true },
            Message::PortalLoginFailed(EventId::from_partial("evt-A"), 0),
            Message::EventFetchFailed {
                event: EventId::from_partial("evt-A"),
                fetch: EventFetch::Schedule,
                unreachable: true,
                issued_at: 0,
            },
            Message::StartClock,
            Message::KeypadButtonPress(KeypadButton::One),
            Message::NoAction,
            Message::TimeUpdaterStarted(mpsc::channel(1).0),
        ];
        for message in background {
            assert!(
                !tap_lands_in_the_zero_gap(&message, &tm, just_past_zero(t0)),
                "{message:?}"
            );
        }
    }

    #[test]
    fn every_listed_tap_is_ignored_in_the_gap() {
        let t0 = Instant::now();
        let (tm, _rx) = running_half(t0);
        for message in clock_taps() {
            assert!(
                tap_lands_in_the_zero_gap(&message, &tm, just_past_zero(t0)),
                "{message:?}"
            );
        }
    }

    /// The values the handlers unwrapped before the gate existed: these are
    /// what crashed the app when a tap landed in the gap.
    #[test]
    fn the_unguarded_tap_would_have_crashed() {
        let t0 = Instant::now();
        let (mut tm, _rx) = running_half(t0);
        let now = just_past_zero(t0);
        assert!(tm.game_clock_time(now).is_none());
        assert!(tm.generate_snapshot(now).is_none());
        assert!(matches!(
            tm.start_ref_timeout(now),
            Err(TournamentManagerError::NeedsUpdate)
        ));
    }

    /// A team timeout's own countdown has a gap of its own: past 0:00 it has no
    /// reading until the updater ends the timeout, and TIME EDIT then failed on
    /// `stop_clock(now).unwrap()`.
    #[test]
    fn a_tap_as_a_team_timeout_runs_out_is_ignored() {
        let t0 = Instant::now();
        let (mut tm, _rx) = running_half(t0);
        let started = t0 + Duration::from_secs(1);
        tm.start_team_timeout(Color::Black, started).unwrap();
        let ends = started + GameConfig::default().team_timeout_duration;
        let past = ends + Duration::from_millis(3);
        assert!(matches!(
            tm.stop_clock(past),
            Err(TournamentManagerError::NeedsUpdate)
        ));
        for message in [Message::EditTime, Message::StopClock] {
            assert!(
                tap_lands_in_the_zero_gap(&message, &tm, past),
                "{message:?}"
            );
            assert!(
                !tap_lands_in_the_zero_gap(&message, &tm, ends - Duration::from_millis(500)),
                "{message:?}"
            );
        }
    }

    /// A rugby penalty shot counts down beside a running game clock.
    #[test]
    fn a_tap_as_a_rugby_penalty_shot_runs_out_is_ignored() {
        let t0 = Instant::now();
        let (mut tm, _rx) = running_half(t0);
        let started = t0 + Duration::from_secs(1);
        tm.start_rugby_penalty_shot(started).unwrap();
        let past = started + GameConfig::default().penalty_shot_duration + Duration::from_millis(3);
        assert!(tm.game_clock_time(past).is_some());
        assert!(tap_lands_in_the_zero_gap(&Message::StopClock, &tm, past));
    }

    /// A ref timeout counts up, so it never runs out: no gap.
    #[test]
    fn a_tap_during_a_ref_timeout_goes_through() {
        let t0 = Instant::now();
        let (mut tm, _rx) = running_half(t0);
        tm.start_ref_timeout(t0 + Duration::from_secs(1)).unwrap();
        let much_later = t0 + Duration::from_secs(60 * 60);
        assert!(!tap_lands_in_the_zero_gap(
            &Message::EditTime,
            &tm,
            much_later
        ));
    }

    /// A half whose team (Black) has used its timeouts, so a revive hold applies.
    /// Returns the engine and an instant just past the half's 0:00.
    fn used_timeout_half(t0: Instant) -> (TournamentManager, watch::Receiver<bool>, Instant) {
        let (mut tm, rx) = running_half(t0);
        let config = GameConfig::default();
        for i in 0..u64::from(config.num_team_timeouts_allowed) {
            tm.start_team_timeout(Color::Black, t0 + Duration::from_secs(2 * i + 1))
                .unwrap();
            tm.end_timeout(t0 + Duration::from_secs(2 * i + 2)).unwrap();
        }
        assert!(tm.can_revive_team_timeout(Color::Black).is_ok());
        let mut past = t0 + config.half_play_duration;
        while tm.game_clock_time(past).is_some() {
            past += Duration::from_millis(1);
        }
        (tm, rx, past)
    }

    /// The 3-second revive hold is a timer, not a tap, so the gate leaves it alone;
    /// its own handler must cope with the gap instead of unwrapping the snapshot.
    #[test]
    fn a_revive_hold_ending_in_the_gap_does_not_crash() {
        let t0 = Instant::now();
        let (mut tm, _rx, past) = used_timeout_half(t0);
        assert_eq!(
            revive_at(&mut tm, Color::Black, past),
            ReviveResult::Revived(None)
        );
    }

    #[test]
    fn a_revive_hold_before_zero_gives_a_snapshot() {
        let t0 = Instant::now();
        let (mut tm, _rx, _past) = used_timeout_half(t0);
        assert!(matches!(
            revive_at(&mut tm, Color::Black, t0 + Duration::from_secs(10)),
            ReviveResult::Revived(Some(_))
        ));
    }

    #[test]
    fn a_revive_hold_that_no_longer_applies_is_refused() {
        let t0 = Instant::now();
        let (mut tm, _rx) = running_half(t0);
        assert_eq!(
            revive_at(&mut tm, Color::Black, t0 + Duration::from_secs(10)),
            ReviveResult::Refused
        );
    }
}

/// Add a remote ID heard over the radio as a new remote, but only while Manage
/// Remotes is open and showing WAITING after ADD, and clear WAITING once answered.
/// The new remote goes to the end of the list, so the page scrolls there to show it.
/// Returns whether the remote was added.
///
/// An ADD wait outlives the page (CANCEL, APPLY or any other route off it) and is
/// resolved by the next press of ANY remote, the in-game buzzer included, so its
/// answer can arrive on any screen, or twice when two waits were left running.
///
/// TIME EDIT is the one screen opened on top of a page: the clock tap keeps that
/// page (`last_app_state`) underneath and puts it back on close. A press while
/// TIME EDIT covers a WAITING Manage Remotes page is answered on that page.
fn take_remote_id(
    state: &mut AppState,
    page_under_time_edit: &mut AppState,
    remotes: Option<&mut Vec<RemoteInfo>>,
    id: RemoteId,
) -> bool {
    let page = if matches!(state, AppState::TimeEdit(..)) {
        page_under_time_edit
    } else {
        state
    };
    match page {
        AppState::EditGameConfig(ConfigPage::Remotes(position, listening)) if *listening => {
            *listening = false;
            match remotes {
                Some(remotes) => {
                    remotes.push(RemoteInfo { id, sound: None });
                    *position = remotes_window_start(remotes.len(), remotes.len());
                    true
                }
                None => {
                    warn!("Ignoring remote {id:?}: no settings are being edited");
                    false
                }
            }
        }
        _ => {
            warn!("Ignoring remote {id:?}: no ADD is waiting for it");
            false
        }
    }
}

/// Where a Portal login answer lands. The answer comes back up to ten seconds after APPLY, and
/// the operator may have left Settings by then. Its screen (Game Options, the failure page or
/// the unusable-key page) is shown only while Settings is still open. Otherwise nothing on
/// screen changes: Game Options with no settings behind it would crash the app, and a failure
/// page would cover whatever the operator is now on, the game screen included. The answer's
/// own work (a good key filed, saved and handed to the uploader) is done either way.
fn login_answer_landing(answer_screen: AppState, settings_open: bool) -> Option<AppState> {
    settings_open.then_some(answer_screen)
}

/// Moves the scroll position of whichever scrolling list is on screen. A pure
/// function of the app state so the rule can be tested: no test can build the app.
fn apply_scroll(state: &mut AppState, which: ScrollOption, up: bool) {
    match *state {
        AppState::PenaltyOverview(ref mut indices) | AppState::WarningOverview(ref mut indices) => {
            let idx = match which {
                ScrollOption::Black => &mut indices.black,
                ScrollOption::White => &mut indices.white,
                ScrollOption::GameParameter | ScrollOption::Equal | ScrollOption::PortalDetail => {
                    unreachable!()
                }
            };
            if up {
                *idx = idx.saturating_sub(1);
            } else {
                *idx = idx.saturating_add(1);
            }
        }
        AppState::FoulOverview(ref mut indices) => {
            let idx = match which {
                ScrollOption::Black => &mut indices.black,
                ScrollOption::Equal => &mut indices.equal,
                ScrollOption::White => &mut indices.white,
                ScrollOption::GameParameter | ScrollOption::PortalDetail => {
                    unreachable!()
                }
            };
            if up {
                *idx = idx.saturating_sub(1);
            } else {
                *idx = idx.saturating_add(1);
            }
        }
        AppState::ParameterList(_, ref mut idx)
        | AppState::EditGameConfig(ConfigPage::Remotes(ref mut idx, _)) => {
            debug_assert_eq!(which, ScrollOption::GameParameter);
            if up {
                *idx = idx.saturating_sub(1);
            } else {
                *idx = idx.saturating_add(1);
            }
        }
        AppState::PortalDetailPage {
            ref mut scroll_index,
        } => {
            debug_assert_eq!(which, ScrollOption::PortalDetail);
            if up {
                *scroll_index = scroll_index.saturating_sub(1);
            } else {
                *scroll_index = scroll_index.saturating_add(1);
            }
        }
        _ => {
            unreachable!();
        }
    };
}

/// Moves `list`'s box on the fouls and warnings summary to `line` and leaves the
/// other box where it is. Does nothing if that page is no longer the one showing.
/// A pure function for the same reason as `apply_scroll`.
fn show_summary_from(state: &mut AppState, list: SummaryList, line: usize) {
    if let AppState::WarningsSummaryPage {
        foul_line,
        warning_line,
    } = state
    {
        match list {
            SummaryList::Fouls => *foul_line = line,
            SummaryList::Warnings => *warning_line = line,
        }
    }
}

#[cfg(test)]
mod scroll_tests {
    use super::*;

    #[test]
    fn each_summary_list_moves_alone() {
        let mut state = AppState::WarningsSummaryPage {
            foul_line: 3,
            warning_line: 4,
        };
        show_summary_from(&mut state, SummaryList::Warnings, 5);
        assert!(
            matches!(
                state,
                AppState::WarningsSummaryPage {
                    foul_line: 3,
                    warning_line: 5
                }
            ),
            "{state:?}"
        );
        show_summary_from(&mut state, SummaryList::Fouls, 6);
        assert!(
            matches!(
                state,
                AppState::WarningsSummaryPage {
                    foul_line: 6,
                    warning_line: 5
                }
            ),
            "{state:?}"
        );
    }

    #[test]
    fn a_summary_press_on_another_page_does_nothing() {
        for list in [SummaryList::Fouls, SummaryList::Warnings] {
            let mut state = AppState::MainPage;
            show_summary_from(&mut state, list, 5);
            assert!(matches!(state, AppState::MainPage), "{list:?}: {state:?}");
        }
    }

    fn remotes_page(index: usize, listening: bool) -> AppState {
        AppState::EditGameConfig(ConfigPage::Remotes(index, listening))
    }

    #[test]
    fn remotes_scroll_down_then_up() {
        let mut state = remotes_page(0, false);
        apply_scroll(&mut state, ScrollOption::GameParameter, false);
        assert!(
            matches!(
                state,
                AppState::EditGameConfig(ConfigPage::Remotes(1, false))
            ),
            "{state:?}"
        );
        apply_scroll(&mut state, ScrollOption::GameParameter, true);
        assert!(
            matches!(
                state,
                AppState::EditGameConfig(ConfigPage::Remotes(0, false))
            ),
            "{state:?}"
        );
    }

    #[test]
    fn remotes_scroll_keeps_waiting_flag() {
        let mut state = remotes_page(1, true);
        apply_scroll(&mut state, ScrollOption::GameParameter, false);
        assert!(
            matches!(
                state,
                AppState::EditGameConfig(ConfigPage::Remotes(2, true))
            ),
            "{state:?}"
        );
    }

    #[test]
    fn remotes_scroll_up_at_top_stays_at_zero() {
        let mut state = remotes_page(0, false);
        apply_scroll(&mut state, ScrollOption::GameParameter, true);
        assert!(
            matches!(
                state,
                AppState::EditGameConfig(ConfigPage::Remotes(0, false))
            ),
            "{state:?}"
        );
    }

    #[test]
    fn remotes_window_start_clamps_to_the_last_full_page() {
        assert_eq!(remotes_window_start(2, 6), 2);
        assert_eq!(remotes_window_start(2, 5), 2);
        assert_eq!(remotes_window_start(2, 4), 1);
        assert_eq!(remotes_window_start(3, 3), 0);
        assert_eq!(remotes_window_start(0, 0), 0);
    }

    #[test]
    fn parameter_list_still_scrolls() {
        let mut state = AppState::ParameterList(ListableParameter::Game, 0);
        apply_scroll(&mut state, ScrollOption::GameParameter, false);
        assert!(
            matches!(state, AppState::ParameterList(ListableParameter::Game, 1)),
            "{state:?}"
        );
    }
}

/// The event a login code from the keypad is sent for: the one held in Settings, else the one
/// the app is linked to. None when there is neither, and then nothing is sent.
fn login_event(held: Option<&EventId>, linked: Option<&EventId>) -> Option<EventId> {
    held.or(linked).cloned()
}

#[cfg(test)]
mod remote_id_tests {
    use super::*;

    fn remotes_page(selected: usize, listening: bool) -> AppState {
        AppState::EditGameConfig(ConfigPage::Remotes(selected, listening))
    }

    fn id() -> RemoteId {
        RemoteId::from(0x1234)
    }

    fn remotes(count: u32) -> Vec<RemoteInfo> {
        (0..count)
            .map(|n| RemoteInfo {
                id: RemoteId::from(n),
                sound: None,
            })
            .collect()
    }

    /// A press with TIME EDIT closed (the page under it is irrelevant then).
    fn take(state: &mut AppState, remotes: Option<&mut Vec<RemoteInfo>>) -> bool {
        take_remote_id(state, &mut AppState::MainPage, remotes, id())
    }

    fn time_edit() -> AppState {
        AppState::TimeEdit(false, Duration::from_secs(300), None)
    }

    #[test]
    fn added_once_and_waiting_cleared_while_add_is_waiting() {
        let mut list = Vec::new();
        let mut state = remotes_page(3, true);
        assert!(take(&mut state, Some(&mut list)));
        assert_eq!(
            list,
            vec![RemoteInfo {
                id: id(),
                sound: None
            }]
        );
        assert!(
            matches!(
                state,
                AppState::EditGameConfig(ConfigPage::Remotes(0, false))
            ),
            "{state:?}"
        );
    }

    #[test]
    fn adding_a_remote_scrolls_it_into_view() {
        for (before, position) in [(0, 0), (1, 0), (2, 0), (3, 1), (4, 2), (5, 3)] {
            let mut list = remotes(before);
            let mut state = remotes_page(0, true);
            assert!(take(&mut state, Some(&mut list)));
            assert_eq!(list.len(), before as usize + 1);
            assert!(
                matches!(
                    state,
                    AppState::EditGameConfig(ConfigPage::Remotes(p, false)) if p == position
                ),
                "{before} remotes before the add: {state:?}"
            );
        }
    }

    #[test]
    fn a_second_copy_of_one_press_is_not_added() {
        // Two ADD waits left running (leave mid-WAITING, come back, ADD again) both
        // resolve on one press, so the same ID arrives twice.
        let mut list = Vec::new();
        let mut state = remotes_page(0, true);
        assert!(take(&mut state, Some(&mut list)));
        assert!(!take(&mut state, Some(&mut list)));
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn ignored_on_the_remotes_page_when_add_is_not_waiting() {
        let mut list = remotes(5);
        let mut state = remotes_page(1, false);
        assert!(!take(&mut state, Some(&mut list)));
        assert_eq!(list.len(), 5);
        assert!(
            matches!(
                state,
                AppState::EditGameConfig(ConfigPage::Remotes(1, false))
            ),
            "{state:?}"
        );
    }

    #[test]
    fn ignored_on_every_other_screen() {
        for state in [
            AppState::MainPage,
            AppState::EditGameConfig(ConfigPage::Main),
            AppState::EditGameConfig(ConfigPage::Sound),
            AppState::EditGameConfig(ConfigPage::Buzzer),
            AppState::ConfirmationPage(ConfirmationKind::UwhPortalKeyUnusable),
        ] {
            let before = format!("{state:?}");
            let mut state = state;
            let mut list = Vec::new();
            assert!(!take(&mut state, Some(&mut list)), "{before}");
            assert!(list.is_empty(), "added on {before}");
            assert_eq!(format!("{state:?}"), before);
        }
    }

    #[test]
    fn no_panic_and_waiting_cleared_without_staged_settings() {
        let mut state = remotes_page(0, true);
        assert!(!take(&mut state, None));
        assert!(
            matches!(
                state,
                AppState::EditGameConfig(ConfigPage::Remotes(0, false))
            ),
            "{state:?}"
        );
    }

    #[test]
    fn added_while_time_edit_is_open_over_a_waiting_remotes_page() {
        // ADD, then the clock tap opens TIME EDIT, which keeps Manage Remotes
        // (still WAITING) underneath and puts it back on close.
        let mut list = remotes(3);
        let mut state = time_edit();
        let mut under = remotes_page(0, true);
        assert!(take_remote_id(
            &mut state,
            &mut under,
            Some(&mut list),
            id()
        ));
        assert_eq!(list.len(), 4);
        assert!(matches!(state, AppState::TimeEdit(..)), "{state:?}");
        assert!(
            matches!(
                under,
                AppState::EditGameConfig(ConfigPage::Remotes(1, false))
            ),
            "{under:?}"
        );
    }

    #[test]
    fn ignored_while_time_edit_is_open_over_any_other_page() {
        for under in [AppState::MainPage, remotes_page(0, false)] {
            let before = format!("{under:?}");
            let mut under = under;
            let mut state = time_edit();
            let mut list = Vec::new();
            assert!(
                !take_remote_id(&mut state, &mut under, Some(&mut list), id()),
                "{before}"
            );
            assert!(list.is_empty(), "added over {before}");
            assert_eq!(format!("{under:?}"), before);
        }
    }

    #[test]
    fn ignored_on_a_waiting_remotes_page_that_time_edit_does_not_cover() {
        // A stale page left in the TIME EDIT slot must not be answered once
        // TIME EDIT is closed.
        let mut list = Vec::new();
        let mut state = AppState::MainPage;
        let mut under = remotes_page(0, true);
        assert!(!take_remote_id(
            &mut state,
            &mut under,
            Some(&mut list),
            id()
        ));
        assert!(list.is_empty());
    }
}

#[cfg(test)]
mod portal_login_late_tests {
    use super::*;

    fn ev(id: &str) -> EventId {
        EventId::from_full(format!("events/{id}")).unwrap()
    }

    /// Every screen a login answer can ask for: success, the two failure pages, and the
    /// unusable-key page.
    fn answer_screens() -> Vec<AppState> {
        vec![
            AppState::EditGameConfig(ConfigPage::Game),
            AppState::ConfirmationPage(ConfirmationKind::UwhPortalLinkFailed(
                PortalTokenResponse::InvalidCode,
            )),
            AppState::ConfirmationPage(ConfirmationKind::UwhPortalLinkFailed(
                PortalTokenResponse::NoPendingLink,
            )),
            AppState::ConfirmationPage(ConfirmationKind::UwhPortalKeyUnusable),
        ]
    }

    #[test]
    fn an_answer_with_settings_open_shows_its_screen() {
        for s in answer_screens() {
            let shown = login_answer_landing(s.clone(), true);
            assert_eq!(
                format!("{shown:?}"),
                format!("{:?}", Some(s)),
                "with Settings open the answer's own screen is shown"
            );
        }
    }

    #[test]
    fn an_answer_after_settings_closed_changes_nothing() {
        for s in answer_screens() {
            let shown = login_answer_landing(s.clone(), false);
            assert!(
                shown.is_none(),
                "with Settings closed the screen must be left alone, got {shown:?} for {s:?}"
            );
        }
    }

    #[test]
    fn login_event_prefers_the_held_event() {
        assert!(login_event(Some(&ev("aaa")), Some(&ev("bbb"))) == Some(ev("aaa")));
        assert!(login_event(None, Some(&ev("bbb"))) == Some(ev("bbb")));
    }

    #[test]
    fn login_event_with_no_event_sends_nothing() {
        assert!(login_event(None, None).is_none());
    }
}

/// Decide when [`time_updater`] should next wake.
///
/// - Clock stopped: `None` — await the next clock-running change.
/// - Clock running with a concrete next-update instant: wake at that instant.
/// - Clock running but no next-update instant (degenerate state): re-poll after
///   [`UPDATER_NO_NEXT_TIME_FALLBACK`] so the state machine can advance.
///
/// Replaces an earlier `next_update_time(now).unwrap()` that crashed the whole
/// app (poisoning the shared game lock) when the value was absent.
fn next_updater_wake(
    clock_running: bool,
    next_update_time: Option<Instant>,
    now: Instant,
) -> Option<Instant> {
    clock_running.then(|| next_update_time.unwrap_or(now + UPDATER_NO_NEXT_TIME_FALLBACK))
}

#[cfg(test)]
mod updater_wake_tests {
    use super::*;

    #[test]
    fn retry_delay_starts_at_the_base_and_doubles() {
        assert_eq!(updater_retry_delay(0), UPDATER_RETRY_BASE);
        assert_eq!(updater_retry_delay(1), Duration::from_millis(200));
        assert_eq!(updater_retry_delay(2), Duration::from_millis(400));
        assert_eq!(updater_retry_delay(3), Duration::from_millis(800));
    }

    #[test]
    fn retry_delay_is_capped_so_a_stuck_fault_cannot_flood_the_log() {
        assert_eq!(updater_retry_delay(4), UPDATER_RETRY_MAX);
        assert_eq!(updater_retry_delay(50), UPDATER_RETRY_MAX);
        assert_eq!(updater_retry_delay(u32::MAX), UPDATER_RETRY_MAX);
    }

    #[test]
    fn first_failure_is_reported_at_once_with_nothing_held_back() {
        let mut failures = UpdaterFailures::default();
        let now = Instant::now();
        let action = failures.record(now);
        assert_eq!(action.report, Some(0));
        assert_eq!(action.retry_after, UPDATER_RETRY_BASE);
    }

    #[test]
    fn repeat_failures_are_held_back_and_counted_until_the_interval_passes() {
        let mut failures = UpdaterFailures::default();
        let start = Instant::now();
        assert_eq!(failures.record(start).report, Some(0));

        // Three more inside the interval: counted, not reported.
        for i in 1..=3 {
            let action = failures.record(start + Duration::from_secs(i));
            assert_eq!(action.report, None, "failure {i} should be held back");
        }

        // Once the interval passes, the next report accounts for all three.
        let action = failures.record(start + UPDATER_REPORT_INTERVAL);
        assert_eq!(action.report, Some(3));

        // And the count starts again.
        assert_eq!(
            failures
                .record(start + UPDATER_REPORT_INTERVAL + Duration::from_secs(1))
                .report,
            None
        );
    }

    /// The whole reason this policy exists. The zero-length-period fault fails at each
    /// period change and SUCCEEDS in between, so any rule that resets on success treats
    /// every failure as the first one: no back-off, and a full report every time.
    #[test]
    fn an_alternating_fault_still_backs_off() {
        let mut failures = UpdaterFailures::default();
        let start = Instant::now();

        // Ten failures a second apart, with successful ticks in the gaps that the policy
        // never hears about — because success is deliberately not an input.
        let mut last = UPDATER_RETRY_BASE;
        for i in 0..10 {
            last = failures.record(start + Duration::from_secs(i)).retry_after;
        }

        assert_eq!(
            last, UPDATER_RETRY_MAX,
            "an alternating fault must reach the retry ceiling, not sit at the base"
        );
    }

    #[test]
    fn a_failure_long_after_the_last_one_is_a_fresh_fault() {
        let mut failures = UpdaterFailures::default();
        let start = Instant::now();
        for i in 0..5 {
            failures.record(start + Duration::from_secs(i));
        }

        // Well past the run window: a new problem, not a continuation of the old one.
        let action = failures.record(start + UPDATER_FAULT_RUN_WINDOW + Duration::from_secs(10));
        assert_eq!(
            action.retry_after, UPDATER_RETRY_BASE,
            "a fresh fault must retry promptly rather than inherit the old back-off"
        );
        // Reported at once (not held behind the old fault's interval), and still
        // accounting for the four that were counted but never reported. No failure is
        // silently dropped, even across a fault boundary — the wording is "since the
        // last report", which stays true regardless of which fault they belonged to.
        assert_eq!(
            action.report,
            Some(4),
            "a fresh fault must be reported at once, and must not discard the unreported \
             failures that came before it"
        );
    }

    #[test]
    fn stopped_clock_has_no_scheduled_wake() {
        let now = Instant::now();
        assert_eq!(next_updater_wake(false, Some(now), now), None);
        assert_eq!(next_updater_wake(false, None, now), None);
    }

    #[test]
    fn running_clock_uses_concrete_next_time() {
        let now = Instant::now();
        let next = now + Duration::from_secs(1);
        assert_eq!(next_updater_wake(true, Some(next), now), Some(next));
    }

    #[test]
    fn running_clock_with_empty_next_time_falls_back_without_panicking() {
        // The FINALS-template crash case: clock running but no concrete next
        // update instant. Must NOT panic; schedules a short re-poll instead.
        let now = Instant::now();
        assert_eq!(
            next_updater_wake(true, None, now),
            Some(now + UPDATER_NO_NEXT_TIME_FALLBACK)
        );
    }
}

fn time_updater() -> impl Stream<Item = Message> {
    use iced::futures::SinkExt;
    debug!("Updater starting");

    iced::stream::channel(100, async |mut msg_tx| {
        let (tx, mut rx) = mpsc::channel(1);

        if msg_tx.try_send(Message::TimeUpdaterStarted(tx)).is_err() {
            error!("Clock updater could not register with the app; updater stopping");
            return;
        }

        let Some(tm) = rx.recv().await else {
            error!("Clock updater never received the game state; updater stopping");
            return;
        };
        let mut clock_running_receiver = tm.lock().get_start_stop_rx();
        let mut next_time = Some(Instant::now());
        let mut retry_after_failure: Option<Instant> = None;
        let mut failures = UpdaterFailures::default();

        loop {
            if let Some(retry_at) = retry_after_failure.take() {
                // A retry pause is a BOUND, so it must not be cancellable. Waiting on the
                // clock-latch channel here would let the failing tick cancel its own
                // pause — `send_clock_running` fires from inside several transitions, and
                // tokio's watch wakes on every send whether or not the value changed — so
                // a fault that touches the latch would spin the loop at full speed. On a
                // Raspberry Pi that is a pinned core for as long as the fault lasts.
                sleep_until(retry_at).await;
            } else if let Some(wake_at) = next_time {
                if wake_at > Instant::now() {
                    match timeout_at(wake_at, clock_running_receiver.changed()).await {
                        Err(_) => {}
                        Ok(Err(_)) => continue,
                        Ok(Ok(())) => {}
                    };
                } else {
                    if clock_running_receiver.has_changed().is_err() {
                        continue;
                    }
                }
            } else {
                debug!("Awaiting a new clock running message");
                if clock_running_receiver.changed().await.is_err() {
                    continue;
                }
            };

            // Read the latch rather than assuming. Waking on the timer used to mean
            // "assume the clock is still running", which is only true while `next_time`
            // is set exclusively for a running clock — an invariant the failure path
            // cannot honour, because a tick that fails as the clock stops still has to
            // retry or the screen, LED panel and overlay keep a stale running value.
            //
            // `borrow_and_update` rather than `borrow`: it marks the value seen, so a send
            // the previous tick made does not leave the next `changed()` resolving
            // instantly and skipping the wait.
            let clock_running = *clock_running_receiver.borrow_and_update();

            // One guarded call. Both a returned failure and an engine panic land here,
            // so there is a single place where a bad tick is handled — and no place
            // where the updater can force-unwrap the engine.
            let tick = catch_unwind(AssertUnwindSafe(|| {
                let mut tm_ = tm.lock();
                let now = Instant::now();
                // Spot a sleep before the tick that would otherwise free-run past it.
                // Inside the existing guard, so a failure here is reported and retried
                // exactly like any other bad tick rather than taking the app down.
                tm_.observe_time_jump(now, time::OffsetDateTime::now_utc())?;
                let (kind, snapshot) = tm_.updater_tick(now)?;
                // Taken inside the SAME guard that generated the snapshot, so the
                // marker and the state it describes can never be separated. Read
                // anywhere else, a queued snapshot could consume it first.
                let caught_up = tm_.take_catch_up_pending();
                let next = next_updater_wake(clock_running, tm_.next_update_time(now), now);
                Ok::<_, TournamentManagerError>((kind, snapshot, caught_up, next))
            }));

            // One failure path, not two. A returned error and a caught panic differ only
            // in how the reason reads; every decision after that — how long to wait,
            // whether to report, what to count — is identical, and keeping two copies of
            // it meant a fix applied to one arm and not the other.
            let (kind, snapshot, caught_up, next) = match tick {
                Ok(Ok(values)) => values,
                failed => {
                    let reason = match failed {
                        Ok(Err(e)) => format!("failed: {e}"),
                        Err(payload) => format!("panicked: {}", panic_reason(&*payload)),
                        Ok(Ok(_)) => unreachable!("handled by the arm above"),
                    };
                    let now = Instant::now();
                    let action = failures.record(now);
                    match action.report {
                        Some(held_back) => {
                            let also = if held_back == 0 {
                                String::new()
                            } else {
                                format!(" ({held_back} further failures since the last report)")
                            };
                            // The state is read just after the tick released the lock, so
                            // it is the state moments after the failure rather than at the
                            // failing statement — close enough to diagnose, and honest
                            // about which it is.
                            error!(
                                "Clock updater tick {reason}{also}. Retrying in {:?}. \
                                 Game state just after the failure: {:#?}",
                                action.retry_after,
                                tm.lock()
                            );
                        }
                        None => trace!("Clock updater tick {reason} (report held back)"),
                    }
                    retry_after_failure = Some(now + action.retry_after);
                    continue;
                }
            };

            // Deliberately NOT reset on success. The fault this survives alternates —
            // fail at a period change, succeed in between — so clearing the policy here
            // would make every failure look like the first one again, which is the exact
            // defect this redesign exists to remove. `UpdaterFailures` ages itself out
            // via `UPDATER_FAULT_RUN_WINDOW` instead.
            next_time = next;

            let msg_type = match kind {
                TickKind::ConfirmScores => Message::ConfirmScores,
                TickKind::AutoConfirmScores => Message::AutoConfirmScores,
                TickKind::NewSnapshot => Message::NewSnapshot,
            };

            if msg_tx
                .send(msg_type(TickUpdate {
                    snapshot,
                    caught_up,
                }))
                .await
                .is_err()
            {
                debug!("App is no longer listening; clock updater stopping");
                break;
            }
        }
    })
}

/// Build a stream that forwards every `PortalEvent` emitted by the
/// background portal-manager task into the iced message loop. The
/// `shared` handle is cloned once by `subscription()` and passed here;
/// on first activation we `.take()` the Receiver out of the `Option`
/// so the stream owns it for the rest of the process's lifetime. The
/// subscription is registered with a stable ID, so iced 0.13 only
/// activates this factory once — a re-activation would find the
/// receiver already taken and emit nothing (which is safe but
/// indicates a bug). If the channel is closed (degraded mode or task
/// shutdown), we end the stream cleanly.
fn portal_event_stream(
    shared: Arc<Mutex<Option<mpsc::Receiver<PortalEvent>>>>,
) -> impl Stream<Item = Message> {
    use iced::futures::SinkExt;
    iced::stream::channel(100, async move |mut msg_tx| {
        // why this cannot panic: the guarded data is a plain Option and
        // no writer panics while holding it; poisoning simply yields the
        // last value, which we then `.take()` out.
        let rx_opt = shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        let Some(mut rx) = rx_opt else {
            debug!("portal_event_stream activated with no receiver; ending stream");
            return;
        };
        while let Some(ev) = rx.recv().await {
            if msg_tx.send(Message::PortalEvent(ev)).await.is_err() {
                break;
            }
        }
    })
}

#[cfg(test)]
mod countdown_beep_tests {
    use super::should_play_countdown_beep;
    use uwh_common::game_snapshot::GamePeriod;

    #[test]
    fn fires_each_second_10_down_to_1_in_each_break() {
        for p in [
            GamePeriod::BetweenGames,
            GamePeriod::HalfTime,
            GamePeriod::PreOvertime,
            GamePeriod::OvertimeHalfTime,
            GamePeriod::PreSuddenDeath,
        ] {
            for s in 1..=10u32 {
                assert!(should_play_countdown_beep(p, s, s + 1, true), "{p:?} @ {s}");
            }
        }
    }

    #[test]
    fn silent_outside_window_when_disabled_or_unchanged() {
        assert!(!should_play_countdown_beep(
            GamePeriod::HalfTime,
            11,
            12,
            true
        ));
        assert!(!should_play_countdown_beep(
            GamePeriod::HalfTime,
            0,
            1,
            true
        ));
        assert!(!should_play_countdown_beep(
            GamePeriod::HalfTime,
            10,
            11,
            false
        ));
        assert!(!should_play_countdown_beep(
            GamePeriod::HalfTime,
            10,
            10,
            true
        ));
    }

    #[test]
    fn never_fires_during_playing_periods() {
        for p in [
            GamePeriod::FirstHalf,
            GamePeriod::SecondHalf,
            GamePeriod::OvertimeFirstHalf,
            GamePeriod::OvertimeSecondHalf,
            GamePeriod::SuddenDeath,
        ] {
            assert!(!should_play_countdown_beep(p, 5, 6, true), "{p:?}");
        }
    }
}

#[cfg(test)]
mod period_end_page_tests {
    use super::*;

    #[test]
    fn only_a_one_period_game_running_out_leaves_the_open_page_up() {
        assert!(!period_end_shows_main_page(GamePeriod::FirstHalf));
        for period in [
            GamePeriod::SecondHalf,
            GamePeriod::OvertimeSecondHalf,
            GamePeriod::SuddenDeath,
        ] {
            assert!(period_end_shows_main_page(period), "{period}");
        }
    }

    /// END TIMEOUT on a rugby penalty shot that kept a second half open at 0:00. The default
    /// config allows overtime, so a level score does not end the game.
    #[test]
    fn end_timeout_opens_the_page_on_a_tie_only_with_confirm_score_on() {
        // (decided, CONFIRM SCORE on, opens the page)
        let table = [
            (false, true, true),
            (false, false, false),
            (true, true, true),
            (true, false, true),
        ];
        for (decided, confirm_score, opens) in table {
            let mut tm = TournamentManager::new(GameConfig::default());
            let start = Instant::now();
            tm.set_period_and_game_clock_time(GamePeriod::SecondHalf, Duration::from_secs(2));
            tm.start_clock(start);
            if decided {
                tm.add_score(uwh_common::color::Color::Black, 1, start);
            }
            tm.start_rugby_penalty_shot(start).unwrap();
            let now = start + Duration::from_secs(3);
            tm.update(now).unwrap();
            assert_eq!(tm.current_period(), GamePeriod::SecondHalf);
            assert_eq!(tm.game_clock_time(now), Some(Duration::ZERO));

            assert_eq!(
                end_timeout_opens_confirm_page(&tm, confirm_score, now),
                Ok(opens),
                "decided {decided}, CONFIRM SCORE on {confirm_score}"
            );
        }
    }
}

#[cfg(test)]
mod period_end_sound_tests {
    use super::{period_end_sounds, start_now_plays_buzzer};
    use uwh_common::game_snapshot::GamePeriod;

    #[test]
    fn start_now_buzzes_like_the_break_running_out() {
        let breaks = [
            GamePeriod::BetweenGames,
            GamePeriod::HalfTime,
            GamePeriod::PreOvertime,
            GamePeriod::OvertimeHalfTime,
            GamePeriod::PreSuddenDeath,
        ];
        let plays = [
            GamePeriod::FirstHalf,
            GamePeriod::SecondHalf,
            GamePeriod::OvertimeFirstHalf,
            GamePeriod::OvertimeSecondHalf,
            GamePeriod::SuddenDeath,
        ];
        for p in breaks {
            assert!(
                start_now_plays_buzzer(p, true),
                "{p:?} with AUTO SOUND START PLAY on"
            );
            assert!(
                !start_now_plays_buzzer(p, false),
                "{p:?} with AUTO SOUND START PLAY off"
            );
        }
        for p in plays {
            assert!(!start_now_plays_buzzer(p, true), "{p:?}");
            assert!(!start_now_plays_buzzer(p, false), "{p:?}");
        }
    }

    #[test]
    fn period_end_sounds_sd() {
        // A limited sudden death counts down to 0:00 and ends play there, like a half.
        assert_eq!(
            period_end_sounds(GamePeriod::SuddenDeath, true),
            (false, true)
        );
        // An unlimited sudden death counts up and has no end to announce.
        assert_eq!(
            period_end_sounds(GamePeriod::SuddenDeath, false),
            (false, false)
        );
        for sd_counts_down in [true, false] {
            assert_eq!(
                period_end_sounds(GamePeriod::SecondHalf, sd_counts_down),
                (false, true)
            );
            assert_eq!(
                period_end_sounds(GamePeriod::PreSuddenDeath, sd_counts_down),
                (true, false)
            );
        }
    }
}

#[cfg(test)]
mod submission_gate_tests {
    use super::recorded_result_matches_ended_game;

    #[test]
    fn result_for_the_same_game_is_submitted() {
        let recorded = "16".to_string();
        assert!(recorded_result_matches_ended_game(
            Some(&recorded),
            &"16".to_string()
        ));
    }

    #[test]
    fn result_for_an_earlier_game_is_not_submitted() {
        // The forfeit incident: game 18 was abandoned mid-play, so the newest recorded
        // result belongs to game 16 and must not be posted against 18.
        let recorded = "16".to_string();
        assert!(!recorded_result_matches_ended_game(
            Some(&recorded),
            &"18".to_string()
        ));
    }

    #[test]
    fn no_recorded_result_is_not_submitted() {
        // First game of the session, or a fresh restart.
        assert!(!recorded_result_matches_ended_game(None, &"18".to_string()));
    }
}

#[cfg(test)]
mod portal_tile_tests {
    use super::{Mode, portal_tile_shown};

    /// `(uses_remote, event_linked, results_waiting)` → tile shown, in every game mode.
    #[test]
    fn portal_tile_shown_table() {
        for mode in [Mode::Hockey6V6, Mode::Hockey3V3, Mode::Rugby] {
            for waiting in [false, true] {
                // A remote source with a linked event: shown, as before.
                assert!(portal_tile_shown(mode, true, true, waiting));
            }
            // A remote source with no event: hidden, unchanged.
            assert!(!portal_tile_shown(mode, true, false, true));
            for linked in [false, true] {
                // MANUAL with results waiting: shown, so they can be discarded.
                assert!(portal_tile_shown(mode, false, linked, true));
                // MANUAL with nothing waiting: hidden.
                assert!(!portal_tile_shown(mode, false, linked, false));
            }
        }
    }

    #[test]
    fn beep_test_never_shows_the_tile() {
        for remote in [false, true] {
            for linked in [false, true] {
                for waiting in [false, true] {
                    assert!(!portal_tile_shown(Mode::BeepTest, remote, linked, waiting));
                }
            }
        }
    }
}

#[cfg(test)]
mod source_tap_tests {
    use super::*;

    #[test]
    fn nothing_selected_switches_at_once() {
        assert_eq!(
            source_tap_outcome(false, false, false),
            SourceTapOutcome::SwitchNow
        );
    }

    /// The confirmation appears only when there is something to lose. A partial
    /// selection is not something to lose: the operator chose fewer
    /// interruptions over an always-identical button (spec, 2026-08-28).
    #[test]
    fn a_fully_linked_game_asks_first() {
        assert_eq!(
            source_tap_outcome(false, false, true),
            SourceTapOutcome::Confirm
        );
    }

    #[test]
    fn a_game_in_progress_refuses() {
        assert_eq!(
            source_tap_outcome(true, false, false),
            SourceTapOutcome::RefusedByGame
        );
    }

    #[test]
    fn queued_results_warn() {
        assert_eq!(
            source_tap_outcome(false, true, false),
            SourceTapOutcome::WarnResultsWaiting
        );
    }

    /// A refusal outranks a confirmation. Asking "shall I clear your game?"
    /// about a switch that is going to be refused anyway is worse than useless:
    /// it offers a choice the refbox will not honour.
    #[test]
    fn a_refusal_outranks_a_confirmation() {
        assert_eq!(
            source_tap_outcome(true, false, true),
            SourceTapOutcome::RefusedByGame
        );
        assert_eq!(
            source_tap_outcome(false, true, true),
            SourceTapOutcome::WarnResultsWaiting
        );
    }

    /// The two refusals have a fixed order between them: a running game is the
    /// more urgent thing to say.
    #[test]
    fn a_game_in_progress_outranks_queued_results() {
        for fully_linked in [false, true] {
            assert_eq!(
                source_tap_outcome(true, true, fully_linked),
                SourceTapOutcome::RefusedByGame
            );
        }
    }

    /// `(moves_site, changes_source, game_in_progress, results_queued)`.
    #[test]
    fn apply_guard_table() {
        use ApplyGuard::*;
        // A site move during a game is refused, whatever else holds.
        for changes in [false, true] {
            for queued in [false, true] {
                assert_eq!(apply_guard(true, changes, true, queued), RefusedByGame);
            }
        }
        let cases = [
            ((true, false, false, true), WarnResultsWaiting),
            // MANUAL GAMES: changes the source without moving the site.
            ((false, true, false, true), WarnResultsWaiting),
            // Mid-game MANUAL GAMES is warned about, not refused by the game.
            ((false, true, true, true), WarnResultsWaiting),
            // e.g. a Sound-page APPLY: nothing switches, so nothing to warn of.
            ((false, false, false, true), Proceed),
            ((true, false, false, false), Proceed),
            ((false, true, true, false), Proceed),
        ];
        for ((moves, changes, game, queued), expected) in cases {
            assert_eq!(
                apply_guard(moves, changes, game, queued),
                expected,
                "apply_guard({moves}, {changes}, {game}, {queued})"
            );
        }
    }

    #[test]
    fn restart_is_locked_during_every_game_period() {
        for p in [
            GamePeriod::FirstHalf,
            GamePeriod::HalfTime,
            GamePeriod::SecondHalf,
            GamePeriod::PreOvertime,
            GamePeriod::OvertimeFirstHalf,
            GamePeriod::OvertimeHalfTime,
            GamePeriod::OvertimeSecondHalf,
            GamePeriod::PreSuddenDeath,
            GamePeriod::SuddenDeath,
        ] {
            assert!(restart_locked_by_game(p), "{p:?}");
        }
    }

    #[test]
    fn restart_is_allowed_between_games() {
        assert!(!restart_locked_by_game(GamePeriod::BetweenGames));
    }

    #[test]
    fn a_bad_custom_address_is_rejected_before_any_results_warning() {
        assert!(apply_rejects_address(
            ConfigPage::CustomSite(false),
            "not a url"
        ));
        assert!(!apply_rejects_address(
            ConfigPage::CustomSite(false),
            "http://192.168.1.5:8080/api/1234-A"
        ));
        assert!(!apply_rejects_address(ConfigPage::Game, "not a url"));
    }

    const SITE_A: &str = "http://192.168.1.5:8080/api/1234-A";
    const SITE_B: &str = "http://192.168.1.5:8080/api/5678-B";

    /// `custom_site_in_use` with the same event held live and staged.
    fn in_use(source: GameSource, site_moves: bool, committed: &str, edited: &str) -> bool {
        let event = EventId::from_partial("1234-A");
        custom_site_in_use(
            source,
            Some(&event),
            Some(&event),
            site_moves,
            committed,
            edited,
        )
    }

    #[test]
    fn an_unedited_site_already_connected_is_in_use() {
        assert!(in_use(GameSource::Custom, false, SITE_A, SITE_A));
    }

    #[test]
    fn a_site_is_not_in_use_while_another_source_is() {
        // Coming back from MANUAL: APPLY is the only control that reconnects,
        // so it must stay lit even though the address is unedited.
        assert!(!in_use(GameSource::Manual, false, SITE_A, SITE_A));
        assert!(!in_use(GameSource::Portal, false, SITE_A, SITE_A));
    }

    #[test]
    fn a_site_with_no_event_held_is_not_in_use() {
        let event = EventId::from_partial("1234-A");
        let with_events = |live: Option<&EventId>, staged: Option<&EventId>| {
            custom_site_in_use(GameSource::Custom, live, staged, false, SITE_A, SITE_A)
        };
        assert!(!with_events(None, None));
        // Cleared only in the editor, by tapping MANUAL GAMES on and off again.
        assert!(!with_events(Some(&event), None));
    }

    #[test]
    fn a_site_the_refbox_would_move_to_is_not_in_use() {
        assert!(!in_use(GameSource::Custom, true, SITE_A, SITE_A));
    }

    #[test]
    fn an_edited_address_is_not_in_use() {
        assert!(!in_use(GameSource::Custom, false, SITE_A, SITE_B));
    }

    #[test]
    fn an_unusable_address_is_not_in_use() {
        assert!(!in_use(GameSource::Custom, false, "not a url", "not a url"));
    }

    #[test]
    fn no_number_entered_keeps_the_stored_game_number() {
        assert_eq!(game_number_after_edit(0, ""), "");
        assert_eq!(game_number_after_edit(0, "5"), "5");
        assert_eq!(game_number_after_edit(7, ""), "7");
    }

    #[test]
    fn pending_switch_returns_to_the_page_it_came_from() {
        assert_eq!(
            PendingSwitch::Tap(GameSource::Manual).return_page(),
            ConfigPage::Game
        );
        assert_eq!(
            PendingSwitch::Apply(ConfigPage::CustomSite(false)).return_page(),
            ConfigPage::CustomSite(false)
        );
        assert_eq!(
            PendingSwitch::Apply(ConfigPage::App).return_page(),
            ConfigPage::App
        );
    }

    #[test]
    fn closing_the_detail_page_opened_from_the_warning_returns_to_settings() {
        for confirm_open in [true, false] {
            assert!(matches!(
                portal_detail_close_target(
                    Some(PortalDetailReturn::Settings(ConfigPage::App)),
                    confirm_open
                ),
                AppState::EditGameConfig(ConfigPage::App)
            ));
            assert!(matches!(
                portal_detail_close_target(None, confirm_open),
                AppState::MainPage
            ));
        }
    }

    /// Otherwise there would be no way back to fix the score.
    #[test]
    fn closing_the_detail_page_opened_from_the_confirm_page_returns_there_while_it_is_open() {
        let ret = Some(PortalDetailReturn::ConfirmScores);
        assert!(matches!(
            portal_detail_close_target(ret, true),
            AppState::ConfirmScores
        ));
        assert!(matches!(
            portal_detail_close_target(ret, false),
            AppState::MainPage
        ));
    }

    #[test]
    fn back_on_the_power_page_returns_to_settings() {
        assert!(matches!(
            power_page_close_target(true),
            AppState::EditGameConfig(ConfigPage::Main)
        ));
        assert!(matches!(power_page_close_target(false), AppState::MainPage));
    }

    #[test]
    fn the_tile_keeps_the_warnings_return_page() {
        let item = ItemId {
            event_id: "e1".to_string(),
            game_number: "3".to_string(),
        };
        let settings = |page| Some(PortalDetailReturn::Settings(page));
        let confirm = Some(PortalDetailReturn::ConfirmScores);
        let add_goal = |confirming| {
            AppState::KeypadPage(
                KeypadPage::AddScore {
                    color: None,
                    team_score: true,
                    confirming,
                },
                0,
            )
        };
        let cases: Vec<(
            AppState,
            Option<PortalDetailReturn>,
            Option<PortalDetailReturn>,
        )> = vec![
            // On the warning: return to the page the switch came from.
            (
                AppState::ConfirmationPage(ConfirmationKind::ResultsWaiting(PendingSwitch::Tap(
                    GameSource::Custom,
                ))),
                None,
                settings(ConfigPage::Game),
            ),
            (
                AppState::ConfirmationPage(ConfirmationKind::ResultsWaiting(PendingSwitch::Apply(
                    ConfigPage::App,
                ))),
                None,
                settings(ConfigPage::App),
            ),
            // On the detail or attention page: keep what was recorded.
            (
                AppState::PortalDetailPage { scroll_index: 2 },
                settings(ConfigPage::App),
                settings(ConfigPage::App),
            ),
            (AppState::PortalDetailPage { scroll_index: 0 }, None, None),
            (
                AppState::PortalAttentionAction {
                    item_id: item,
                    discard_armed: false,
                },
                settings(ConfigPage::Game),
                settings(ConfigPage::Game),
            ),
            (
                AppState::PortalDetailPage { scroll_index: 0 },
                confirm,
                confirm,
            ),
            // While the score is being confirmed: back to the confirm page, from the add-goal
            // page it opens too, but not from the same page opened during play.
            (AppState::ConfirmScores, None, confirm),
            (add_goal(true), settings(ConfigPage::Game), confirm),
            (add_goal(false), None, None),
            // Anywhere else: the main page, even with a stale value recorded.
            (AppState::MainPage, settings(ConfigPage::Game), None),
            (AppState::EditGameConfig(ConfigPage::Game), None, None),
            (
                AppState::ConfirmationPage(ConfirmationKind::GameNumberChangedFromApply),
                settings(ConfigPage::Game),
                None,
            ),
        ];
        for (state, current, expected) in cases {
            assert_eq!(
                portal_detail_return_on_open(&state, current),
                expected,
                "state {state:?}, current {current:?}"
            );
        }
    }

    #[test]
    fn reply_from_the_current_site_is_accepted() {
        assert!(reply_is_current(0, 0));
        assert!(reply_is_current(7, 7));
    }

    #[test]
    fn reply_from_a_departed_site_is_rejected() {
        // The refbox has moved on since the request went out.
        assert!(!reply_is_current(0, 1));
        assert!(!reply_is_current(3, 9));
    }

    #[test]
    fn a_stamp_from_the_future_is_also_rejected() {
        // Cannot happen today, but the rule is equality, not "not older than".
        // Anything but an exact match is data of uncertain origin, which this
        // guard exists to refuse.
        assert!(!reply_is_current(5, 2));
    }
}

#[cfg(test)]
mod time_edit_changes_tests {
    use super::*;

    #[test]
    fn time_edit_changes_returns_only_what_the_operator_changed() {
        let s = Duration::from_secs;
        assert_eq!(
            time_edit_changes(true, (s(0), Some(s(30))), (s(600), Some(s(5)))),
            (None, None)
        );
        assert_eq!(
            time_edit_changes(false, (s(0), None), (s(0), None)),
            (None, None)
        );
        assert_eq!(
            time_edit_changes(false, (s(0), Some(s(30))), (s(600), Some(s(30)))),
            (Some(s(600)), None)
        );
        assert_eq!(
            time_edit_changes(false, (s(0), Some(s(30))), (s(0), Some(s(5)))),
            (None, Some(s(5)))
        );
    }
}

#[cfg(test)]
mod side_exit_resumes_clock_tests {
    use super::side_exit_resumes_clock;

    #[test]
    fn side_exit_resumes_clock_when_it_was_running() {
        // The Portal health tile, opened from TIME EDIT on a running game.
        assert!(side_exit_resumes_clock(true, false, false, false));
    }

    #[test]
    fn side_exit_resumes_clock_not_when_opened_stopped() {
        assert!(!side_exit_resumes_clock(false, false, false, false));
    }

    #[test]
    fn side_exit_resumes_clock_not_after_apply_or_cancel() {
        // APPLY / CANCEL resume it themselves; on a parked court their start is
        // refused, and it must not be tried a second time.
        assert!(!side_exit_resumes_clock(true, true, false, false));
    }

    #[test]
    fn side_exit_resumes_clock_not_while_a_score_confirmation_is_pending() {
        // END TIMEOUT that ends the game: the confirm flow owns the clock.
        assert!(!side_exit_resumes_clock(true, false, false, true));
    }

    #[test]
    fn side_exit_resumes_clock_not_when_already_running() {
        assert!(!side_exit_resumes_clock(true, false, true, false));
    }
}

#[cfg(test)]
mod schedule_reply_action_tests {
    use super::{ScheduleReplyAction, schedule_reply_action};

    #[test]
    fn a_stale_reply_is_discarded_even_during_time_edit() {
        assert_eq!(
            schedule_reply_action(true, 1, 2),
            ScheduleReplyAction::Discard
        );
    }

    #[test]
    fn a_current_reply_during_time_edit_is_held() {
        assert_eq!(schedule_reply_action(true, 2, 2), ScheduleReplyAction::Hold);
    }

    #[test]
    fn a_current_reply_outside_time_edit_is_acted_on() {
        assert_eq!(schedule_reply_action(false, 2, 2), ScheduleReplyAction::Act);
    }

    #[test]
    fn a_stale_reply_outside_time_edit_is_discarded() {
        assert_eq!(
            schedule_reply_action(false, 1, 2),
            ScheduleReplyAction::Discard
        );
    }
}

#[cfg(test)]
mod schedule_waits_on_settings_tests {
    use super::{GamePeriod, schedule_waits_on_settings};

    #[test]
    fn a_schedule_that_arrived_in_settings_runs_only_between_games() {
        let between = GamePeriod::BetweenGames;
        assert!(schedule_waits_on_settings(true, true, between));
        // Nothing arrived while Settings was open.
        assert!(!schedule_waits_on_settings(false, true, between));
        // Dropped since, by going to MANUAL GAMES.
        assert!(!schedule_waits_on_settings(true, false, between));
        assert!(!schedule_waits_on_settings(
            true,
            true,
            GamePeriod::FirstHalf
        ));
    }
}

#[cfg(test)]
mod reply_source_tests {
    use super::{GameSource, LinkCommit, link_commit, reply_source};

    /// A reply arriving after a merely STAGED remote-to-remote change still
    /// belongs to the committed source. Following the stage instead would file
    /// the departed site's schedule under the site just arrived at — the leak
    /// the per-source store exists to close.
    #[test]
    fn a_staged_remote_does_not_redirect_a_reply() {
        assert_eq!(
            reply_source(GameSource::Portal, Some(GameSource::Custom)),
            GameSource::Portal
        );
        assert_eq!(
            reply_source(GameSource::Custom, Some(GameSource::Portal)),
            GameSource::Custom
        );
    }

    /// Would have failed before the fix. No site serves Manual, so no request is
    /// ever issued for it; a reply landing while Manual is committed belongs to
    /// the remote the operator staged. Resolving it against Manual discarded it
    /// silently, leaving COURT and GAME unfillable.
    #[test]
    fn a_reply_over_committed_manual_resolves_against_the_staged_remote() {
        assert_eq!(
            reply_source(GameSource::Manual, Some(GameSource::Portal)),
            GameSource::Portal
        );
        assert_eq!(
            reply_source(GameSource::Manual, Some(GameSource::Custom)),
            GameSource::Custom
        );
    }

    /// With no editor open there is nothing staged, so Manual stays Manual —
    /// the fallback must not invent a source.
    #[test]
    fn manual_with_nothing_staged_stays_manual() {
        assert_eq!(reply_source(GameSource::Manual, None), GameSource::Manual);
        assert_eq!(reply_source(GameSource::Portal, None), GameSource::Portal);
    }

    #[test]
    fn an_owned_selection_is_committed_whatever_the_source() {
        for source in [GameSource::Portal, GameSource::Custom, GameSource::Manual] {
            assert_eq!(link_commit(true, source), LinkCommit::Staged);
        }
    }

    /// Applying Manual means there is no link, so the committed one goes.
    #[test]
    fn applying_manual_clears_the_committed_link() {
        assert_eq!(link_commit(false, GameSource::Manual), LinkCommit::Clear);
    }

    /// Would have failed before the fix: this returned `Clear`, which wiped the
    /// committed event/court/schedule and let `persist_link_session` delete
    /// portal_link.json — reachable with nothing worse than a portal event list
    /// that had not loaded yet.
    #[test]
    fn an_unowned_remote_selection_leaves_the_committed_link_alone() {
        assert_eq!(link_commit(false, GameSource::Portal), LinkCommit::Leave);
        assert_eq!(link_commit(false, GameSource::Custom), LinkCommit::Leave);
    }
}

#[cfg(test)]
mod picker_roster_game_tests {
    use super::{GamePeriod, GameSnapshot, picker_roster_game};

    fn snap(period: GamePeriod, game: &str, next: &str) -> GameSnapshot {
        GameSnapshot {
            current_period: period,
            game_number: game.to_string(),
            next_game_number: next.to_string(),
            ..GameSnapshot::default()
        }
    }

    /// Before the first kickoff of a session the app sits in BetweenGames with no
    /// prior game, and the picker must already offer the first game's roster --
    /// the requirement this change exists for. Before the fix nothing is offered
    /// there at all and every picker falls through to the 0-9 pad.
    #[test]
    fn before_the_first_kickoff_follows_the_upcoming_game() {
        assert_eq!(
            picker_roster_game(&snap(GamePeriod::BetweenGames, "0", "27")),
            Some(&"27".to_string()),
        );
    }

    /// An entry made anywhere in the break belongs to the game about to start, so
    /// the picker follows that game from the whistle -- it must not switch partway
    /// through the break. `is_old_game` marks the engine's changeover partway in;
    /// it must make no difference here.
    #[test]
    fn the_whole_break_follows_the_upcoming_game() {
        for is_old_game in [true, false] {
            let mut s = snap(GamePeriod::BetweenGames, "27", "15");
            s.is_old_game = is_old_game;
            assert_eq!(
                picker_roster_game(&s),
                Some(&"15".to_string()),
                "is_old_game={is_old_game} must not change which game the picker follows",
            );
        }
    }

    /// Compile-time guard for the list below. This match has no wildcard arm, so
    /// adding a `GamePeriod` variant stops this file compiling and forces whoever
    /// adds it to say what the picker should do in that period, instead of the
    /// new period silently escaping an enumerated list. `GamePeriod` cannot be
    /// iterated here -- that would need a derive in `uwh-common`, which this
    /// branch does not touch -- so this is the next best thing.
    fn is_between_games(period: GamePeriod) -> bool {
        match period {
            GamePeriod::BetweenGames => true,
            GamePeriod::FirstHalf
            | GamePeriod::HalfTime
            | GamePeriod::SecondHalf
            | GamePeriod::PreOvertime
            | GamePeriod::OvertimeFirstHalf
            | GamePeriod::OvertimeHalfTime
            | GamePeriod::OvertimeSecondHalf
            | GamePeriod::PreSuddenDeath
            | GamePeriod::SuddenDeath => false,
        }
    }

    /// During play the copy pinned at kickoff is used, so an answer from the site
    /// that arrives mid-game (the kickoff itself asks for the next game's teams)
    /// cannot move the grid under the operator's hand. This is the guarantee the
    /// original grid design was built on and it must survive this change.
    #[test]
    fn during_play_keeps_the_kickoff_copy() {
        for period in [
            GamePeriod::FirstHalf,
            GamePeriod::HalfTime,
            GamePeriod::SecondHalf,
            GamePeriod::PreOvertime,
            GamePeriod::OvertimeFirstHalf,
            GamePeriod::OvertimeHalfTime,
            GamePeriod::OvertimeSecondHalf,
            GamePeriod::PreSuddenDeath,
            GamePeriod::SuddenDeath,
        ] {
            assert!(
                !is_between_games(period),
                "{period:?} is BetweenGames -- it does not belong in this list",
            );
            assert_eq!(
                picker_roster_game(&snap(period, "27", "15")),
                None,
                "{period:?} must keep the roster pinned at kickoff",
            );
        }
    }
}

#[cfg(test)]
mod court_schedule_for_tests {
    use super::*;
    use time::OffsetDateTime;
    use uwh_common::uwhportal::schedule::{Game, ScheduledTeam, TimingRule};

    fn game_on(number: &str, court: &str, rule: &str) -> Game {
        Game {
            number: number.to_string(),
            dark: ScheduledTeam::new_team_id(TeamId::from_partial("dark")),
            light: ScheduledTeam::new_team_id(TeamId::from_partial("light")),
            start_time: OffsetDateTime::UNIX_EPOCH,
            court: court.to_string(),
            timing_rule: rule.to_string(),
            dark_partner: None,
            light_partner: None,
            referee_assignments: None,
            description: None,
            score: None,
            not_played: None,
        }
    }

    fn rule(name: &str) -> TimingRule {
        TimingRule {
            name: name.to_string(),
            team_timeout_count: 1,
            team_timeouts_counted_per_half: true,
            overtime_allowed: false,
            sudden_death_allowed: false,
            single_period: false,
            last_2_min_stop_time: false,
            half_play_duration: Duration::from_secs(600),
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
    }

    fn schedule_of(games: Vec<Game>, timing_rules: Vec<TimingRule>) -> Schedule {
        Schedule {
            event_id: EventId::from_full("events/1889-B").unwrap(),
            games: games.into_iter().map(|g| (g.number.clone(), g)).collect(),
            non_game_entries: Vec::new(),
            groups: Vec::new(),
            timing_rules,
            standings_order: None,
            final_results_order: None,
            referees_by_game_number: None,
        }
    }

    /// The flooding case. Every one of these games used to write its own warning line,
    /// on every schedule receipt -- every REFRESH and every periodic portal health
    /// check. They now come back as one collection, so the caller reports them once.
    #[test]
    fn every_unresolvable_game_is_reported_together_not_one_by_one() {
        let games: Vec<Game> = (1..=40)
            .map(|n| game_on(&n.to_string(), "Court 1", "Missing"))
            .collect();
        let schedule = schedule_of(games, Vec::new());

        let (for_engine, unresolved) = court_schedule_for(Some(&schedule), Some("Court 1"));

        assert!(
            for_engine.is_empty(),
            "a game with no timing rule must not reach the engine: default period \
             lengths would place it confidently at a position that does not exist"
        );
        assert_eq!(
            unresolved.len(),
            40,
            "all 40 must come back in ONE collection for the caller to report in one \
             line, not 40 reports from inside the loop"
        );
    }

    /// A skipped game must never reach the engine's catch-up, whether or not its
    /// timing rule resolves.
    #[test]
    fn court_schedule_leaves_out_skipped_games() {
        use uwh_common::uwhportal::schedule::{GameScore, GameScoreSide};
        let forfeited = |game: Game| Game {
            score: Some(GameScore {
                dark: None,
                light: Some(GameScoreSide {
                    value: None,
                    forfeit: true,
                }),
            }),
            ..game
        };
        let schedule = schedule_of(
            vec![
                game_on("1", "Court 1", "RR"),
                forfeited(game_on("2", "Court 1", "RR")),
                forfeited(game_on("3", "Court 1", "Missing")),
                game_on("4", "Court 1", "Missing"),
            ],
            vec![rule("RR")],
        );

        let (for_engine, unresolved) = court_schedule_for(Some(&schedule), Some("Court 1"));

        let for_engine: Vec<&str> = for_engine.iter().map(|g| g.number.as_str()).collect();
        assert_eq!(for_engine, vec!["1"]);
        assert_eq!(unresolved, vec!["4".to_string()]);
    }

    /// A resolvable game reaches the engine with its own timing rule, and says nothing.
    #[test]
    fn a_resolvable_game_reaches_the_engine_silently() {
        let schedule = schedule_of(vec![game_on("27", "Court 1", "RR")], vec![rule("RR")]);

        let (for_engine, unresolved) = court_schedule_for(Some(&schedule), Some("Court 1"));

        assert_eq!(for_engine.len(), 1);
        assert_eq!(for_engine[0].number, "27");
        assert_eq!(
            for_engine[0].config.half_play_duration,
            Duration::from_secs(600),
            "the game must carry the configuration its own timing rule supplies"
        );
        assert!(
            unresolved.is_empty(),
            "nothing to report when every game resolved"
        );
    }

    /// Another court's unresolvable games are not this court's problem, and must not be
    /// reported as though they were.
    #[test]
    fn another_courts_games_are_neither_used_nor_reported() {
        let schedule = schedule_of(
            vec![
                game_on("27", "Court 1", "RR"),
                game_on("28", "Court 2", "Missing"),
            ],
            vec![rule("RR")],
        );

        let (for_engine, unresolved) = court_schedule_for(Some(&schedule), Some("Court 1"));

        assert_eq!(for_engine.len(), 1);
        assert!(unresolved.is_empty());
    }

    /// Manual mode: no schedule, or no court selected, means nothing to push and
    /// nothing to say.
    #[test]
    fn no_schedule_or_no_court_gives_nothing_either_way() {
        let schedule = schedule_of(vec![game_on("27", "Court 1", "Missing")], Vec::new());

        assert_eq!(
            court_schedule_for(None, Some("Court 1")),
            (Vec::new(), Vec::new())
        );
        assert_eq!(
            court_schedule_for(Some(&schedule), None),
            (Vec::new(), Vec::new())
        );
    }
}

#[cfg(test)]
mod rosters_for_scheduled_game_tests {
    use super::*;
    use time::OffsetDateTime;
    use uwh_common::uwhportal::schedule::{Game, ScheduledTeam};

    fn game_on(number: &str, court: &str) -> Game {
        Game {
            number: number.to_string(),
            dark: ScheduledTeam::new_team_id(TeamId::from_partial("dark")),
            light: ScheduledTeam::new_team_id(TeamId::from_partial("light")),
            start_time: OffsetDateTime::UNIX_EPOCH,
            court: court.to_string(),
            timing_rule: "RR".to_string(),
            dark_partner: None,
            light_partner: None,
            referee_assignments: None,
            description: None,
            score: None,
            not_played: None,
        }
    }

    fn schedule_with(game: Game) -> Schedule {
        Schedule {
            event_id: EventId::from_full("events/1889-B").unwrap(),
            games: std::iter::once((game.number.clone(), game)).collect(),
            non_game_entries: Vec::new(),
            groups: Vec::new(),
            timing_rules: Vec::new(),
            standings_order: None,
            final_results_order: None,
            referees_by_game_number: None,
        }
    }

    fn cached_rosters() -> BTreeMap<TeamId, Vec<u8>> {
        BTreeMap::from([
            (TeamId::from_partial("dark"), vec![3, 6, 9]),
            (TeamId::from_partial("light"), vec![2, 7]),
        ])
    }

    /// The ordinary case: a game on this court supplies both teams' numbers.
    #[test]
    fn a_game_on_this_court_supplies_both_rosters() {
        let schedule = schedule_with(game_on("27", "Court 1"));
        let out = rosters_for_scheduled_game(
            Some(&schedule),
            &cached_rosters(),
            Some("Court 1"),
            &"27".to_string(),
        );
        assert_eq!(out[Color::Black], vec![3, 6, 9]);
        assert_eq!(out[Color::White], vec![2, 7]);
    }

    /// When no next game is scheduled the engine synthesises a game number by
    /// incrementing the current one, and game numbers are unique across a whole
    /// event rather than per court -- so that invented number can name a real
    /// game being played somewhere else. Offering its two teams would be
    /// confidently wrong, with nothing on screen to say so. The number pad,
    /// which claims nothing, is the right answer instead.
    #[test]
    fn a_game_on_another_court_supplies_nothing() {
        let schedule = schedule_with(game_on("28", "Court 2"));
        let out = rosters_for_scheduled_game(
            Some(&schedule),
            &cached_rosters(),
            Some("Court 1"),
            &"28".to_string(),
        );
        assert!(
            out[Color::Black].is_empty(),
            "another court's dark team must not be offered",
        );
        assert!(
            out[Color::White].is_empty(),
            "another court's light team must not be offered",
        );
    }

    /// No court selected is not a mismatch. Every existing caller keeps the
    /// behaviour it has today rather than silently losing its grid in a state
    /// that has never been exercised.
    #[test]
    fn no_current_court_still_supplies_the_roster() {
        let schedule = schedule_with(game_on("27", "Court 1"));
        let out =
            rosters_for_scheduled_game(Some(&schedule), &cached_rosters(), None, &"27".to_string());
        assert_eq!(out[Color::Black], vec![3, 6, 9]);
        assert_eq!(out[Color::White], vec![2, 7]);
    }

    /// With no schedule there is nothing to look a roster up in, so every team
    /// gets the number pad. This is what "the portal is off means the pad" rests
    /// on, and it is asserted here rather than left to the invariant that Manual
    /// mode always coincides with an absent schedule -- that invariant lives
    /// three hops away in another module and nothing here pins it.
    #[test]
    fn no_schedule_supplies_nothing() {
        let out =
            rosters_for_scheduled_game(None, &cached_rosters(), Some("Court 1"), &"27".to_string());
        assert!(out[Color::Black].is_empty());
        assert!(out[Color::White].is_empty());
    }

    /// The other shape the synthesised number takes: one that is in no schedule
    /// at all.
    #[test]
    fn an_unknown_game_supplies_nothing() {
        let schedule = schedule_with(game_on("27", "Court 1"));
        let out = rosters_for_scheduled_game(
            Some(&schedule),
            &cached_rosters(),
            Some("Court 1"),
            &"99".to_string(),
        );
        assert!(out[Color::Black].is_empty());
        assert!(out[Color::White].is_empty());
    }
}

#[cfg(test)]
mod rosters_to_fetch_tests {
    use super::*;
    use time::OffsetDateTime;
    use uwh_common::uwhportal::schedule::{Game, ScheduledTeam};

    fn team(id: &str) -> ScheduledTeam {
        ScheduledTeam::new_team_id(TeamId::from_partial(id))
    }

    fn game(number: &str, dark: ScheduledTeam, light: ScheduledTeam) -> (GameNumber, Game) {
        let game = Game {
            number: number.to_string(),
            dark,
            light,
            start_time: OffsetDateTime::UNIX_EPOCH,
            court: "Court 1".to_string(),
            timing_rule: "RR".to_string(),
            dark_partner: None,
            light_partner: None,
            referee_assignments: None,
            description: None,
            score: None,
            not_played: None,
        };
        (game.number.clone(), game)
    }

    fn schedule() -> Schedule {
        Schedule {
            event_id: EventId::from_full("events/1889-B").unwrap(),
            games: [
                game("1", team("a"), team("b")),
                game("2", team("c"), team("d")),
                game(
                    "3",
                    team("c"),
                    ScheduledTeam::new_pending_assignment_name("Winner of 1"),
                ),
            ]
            .into_iter()
            .collect(),
            non_game_entries: Vec::new(),
            groups: Vec::new(),
            timing_rules: Vec::new(),
            standings_order: None,
            final_results_order: None,
            referees_by_game_number: None,
        }
    }

    /// Asks the rule with lists held for `held`, and checks it asks for exactly
    /// `expected`, each team once.
    fn check(held: &[&str], next_game: Option<&str>, expected: &[&str]) {
        let held = held
            .iter()
            .map(|id| (TeamId::from_partial(id), vec![1, 2]))
            .collect();
        let next_game = next_game.map(str::to_string);
        let asked = rosters_to_fetch(&schedule(), &held, next_game.as_ref());

        let unique: BTreeSet<TeamId> = asked.iter().cloned().collect();
        let expected: BTreeSet<TeamId> = expected.iter().map(TeamId::from_partial).collect();
        assert_eq!(unique, expected);
        assert_eq!(asked.len(), unique.len(), "a team was asked for twice");
    }

    const HELD_ALL: [&str; 4] = ["a", "b", "c", "d"];

    /// A number corrected on the site after the first fetch must reach the
    /// refbox before the next game starts.
    #[test]
    fn next_game_teams_are_asked_for_though_held() {
        check(&HELD_ALL, Some("2"), &["c", "d"]);
    }

    /// The rest of the event is not asked for again at the end of every game.
    #[test]
    fn other_held_teams_are_not_asked_for_again() {
        check(&HELD_ALL, Some("1"), &["a", "b"]);
    }

    #[test]
    fn a_next_game_team_not_held_is_asked_for_once() {
        check(&["a", "b", "d"], Some("2"), &["c", "d"]);
    }

    #[test]
    fn an_undecided_slot_is_not_asked_for() {
        check(&HELD_ALL, Some("3"), &["c"]);
    }

    #[test]
    fn no_next_game_asks_only_for_teams_not_held() {
        check(&["a", "b", "c"], None, &["d"]);
    }

    #[test]
    fn a_next_game_missing_from_the_schedule_adds_nothing() {
        check(&HELD_ALL, Some("99"), &[]);
    }
}

#[cfg(test)]
mod snapshot_transition_tests {
    use super::*;
    use time::OffsetDateTime;

    /// A snapshot generated BEFORE a catch-up must not be read as the catch-up.
    /// The updater channel buffers 100 messages, so a pre-jump snapshot can still
    /// be queued when the engine re-places itself; if that snapshot carried the
    /// marker, the real post-jump snapshot would arrive unmarked and its move to
    /// BetweenGames would be read as a game ending -- publishing a result for a
    /// game that was slept through.
    #[test]
    fn a_stale_snapshot_is_not_mistaken_for_a_catch_up() {
        let before = GameSnapshot {
            game_number: "2".to_string(),
            current_period: GamePeriod::SecondHalf,
            ..Default::default()
        };

        // Same game, one second later, and NOT marked -- an ordinary tick that was
        // sitting in the queue when the catch-up happened.
        let stale = GameSnapshot {
            secs_in_period: before.secs_in_period.saturating_sub(1),
            ..before.clone()
        };

        assert_eq!(
            snapshot_transition(&before, &stale, None, stale.current_period),
            SnapshotTransition::Nothing
        );

        // The genuine catch-up snapshot: a different game, and marked.
        let caught_up = GameSnapshot {
            game_number: "5".to_string(),
            current_period: GamePeriod::BetweenGames,
            ..Default::default()
        };

        assert_eq!(
            snapshot_transition(
                &before,
                &caught_up,
                Some(CatchUp::NewGame),
                caught_up.current_period
            ),
            SnapshotTransition::CaughtUpToNewGame
        );
    }

    /// The other side of the same race, and the hole the first version of this fix left
    /// open. Between the catch-up tick and the delivery of its queued message, a
    /// synchronous update -- a schedule arriving is one -- can store a snapshot that has
    /// ALREADY advanced to the placed game. The marked message then arrives with a
    /// `prev` that names the same game as `next`, and anything deciding by comparison
    /// concludes nothing happened: no kickoff refresh, so the grid keeps the previous
    /// game's cap numbers and the court parks at 0:00 when the placed game ends.
    ///
    /// The engine's own answer cannot be stolen this way, because it describes what the
    /// catch-up did rather than what two snapshots look like.
    #[test]
    fn a_catch_up_is_still_one_when_the_app_already_advanced() {
        let already_advanced = GameSnapshot {
            game_number: "5".to_string(),
            current_period: GamePeriod::SecondHalf,
            ..Default::default()
        };
        let marked = GameSnapshot {
            game_number: "5".to_string(),
            current_period: GamePeriod::SecondHalf,
            ..Default::default()
        };

        assert_eq!(
            snapshot_transition(
                &already_advanced,
                &marked,
                Some(CatchUp::NewGame),
                marked.current_period
            ),
            SnapshotTransition::CaughtUpToNewGame,
            "the engine said the catch-up changed game; the app's own previous \
             snapshot has no vote"
        );
    }

    /// The marker is what stops a catch-up into a break being read as a game end.
    /// Without it this pair publishes a result for a game nobody played.
    #[test]
    fn a_catch_up_into_a_break_does_not_end_a_game() {
        let before = GameSnapshot {
            game_number: "2".to_string(),
            current_period: GamePeriod::SecondHalf,
            ..Default::default()
        };

        let into_break = GameSnapshot {
            game_number: "5".to_string(),
            current_period: GamePeriod::BetweenGames,
            ..Default::default()
        };

        // Which variant the engine sends decides what the app owes the new state, but
        // neither of them may be read as a game having ended.
        assert_eq!(
            snapshot_transition(
                &before,
                &into_break,
                Some(CatchUp::SameGame),
                into_break.current_period
            ),
            SnapshotTransition::Nothing,
            "the break path leaves the game number alone, so nothing started either"
        );
        assert_eq!(
            snapshot_transition(
                &before,
                &into_break,
                Some(CatchUp::NewGame),
                into_break.current_period
            ),
            SnapshotTransition::CaughtUpToNewGame
        );
        // The same pair with NO marker is an ordinary game end -- which is exactly the
        // wrong answer, and exactly what a stolen marker produces.
        assert_eq!(
            snapshot_transition(&before, &into_break, None, into_break.current_period),
            SnapshotTransition::GameEnded
        );
    }

    /// An ordinary kickoff and an ordinary game end are unchanged by the marker's
    /// existence.
    #[test]
    fn ordinary_transitions_are_unaffected() {
        let between = GameSnapshot {
            current_period: GamePeriod::BetweenGames,
            ..Default::default()
        };
        let playing = GameSnapshot {
            current_period: GamePeriod::FirstHalf,
            ..Default::default()
        };

        assert_eq!(
            snapshot_transition(&between, &playing, None, playing.current_period),
            SnapshotTransition::GameStarted
        );
        assert_eq!(
            snapshot_transition(&playing, &between, None, between.current_period),
            SnapshotTransition::GameEnded
        );
        assert_eq!(
            snapshot_transition(&playing, &playing, None, playing.current_period),
            SnapshotTransition::Nothing
        );
    }

    /// The whole seam in one tick, which nothing else exercises end to end:
    /// `observe_time_jump` re-places the engine, `updater_tick` builds the snapshot that
    /// describes the new position, `take_catch_up_pending` is read under the SAME lock,
    /// and the pair is handed to `snapshot_transition` exactly as the clock updater
    /// hands it over.
    ///
    /// Each half of this is tested on its own, and both halves stay green if the marker
    /// is consumed in the wrong place -- taken before the tick, taken outside the guard,
    /// or dropped by the tick that generated it. What comes back then is an unmarked
    /// snapshot whose move to BetweenGames reads as a game ending, and a result is
    /// published for a game the machine slept through: the precise defect this branch
    /// exists to fix.
    #[test]
    fn the_catch_up_marker_arrives_with_its_own_tick() {
        let mut tm = TournamentManager::new(GameConfig::default());
        let now = Instant::now();
        let wall = OffsetDateTime::now_utc();

        let game = |number: &str, mins: i64| ScheduledGame {
            number: number.into(),
            start_time: wall + time::Duration::minutes(mins),
            config: GameConfig::default(),
            timing: None,
        };
        tm.set_court_schedule(vec![game("1", 0), game("7", 60)]);
        tm.set_next_game(NextGameInfo {
            number: "1".into(),
            timing: None,
            start_time: Some(wall),
        });
        tm.start_play_now(now).unwrap();
        tm.start_clock(now);
        // Prime the detector, then take the snapshot the app would be holding.
        tm.observe_time_jump(now, wall).unwrap();
        let (_, before) = tm.updater_tick(now).unwrap();
        assert_eq!(before.game_number, "1", "precondition: game 1 is running");
        assert_eq!(
            tm.take_catch_up_pending(),
            None,
            "precondition: an ordinary tick carries no marker"
        );

        // Sleep through the rest of game 1 and into game 7. This is verbatim what the
        // clock updater does inside its one lock guard.
        tm.observe_time_jump(now, wall + time::Duration::minutes(65))
            .unwrap();
        let (_, snapshot) = tm.updater_tick(now).unwrap();
        let caught_up = tm.take_catch_up_pending();

        assert_eq!(
            snapshot.game_number, "7",
            "the tick's own snapshot must describe the game the catch-up landed in"
        );
        assert_eq!(
            caught_up,
            Some(CatchUp::NewGame),
            "the marker must still be there for the tick that produced this snapshot"
        );
        assert_eq!(
            snapshot_transition(&before, &snapshot, caught_up, snapshot.current_period),
            SnapshotTransition::CaughtUpToNewGame,
            "the pair the updater sends must ask the app for a kickoff refresh, not a \
             result submission"
        );
        assert_eq!(
            tm.take_catch_up_pending(),
            None,
            "reading the marker must clear it, so the next tick is not marked too"
        );
    }

    /// A tick generated just before a mid-game RESTART can still be queued when the
    /// restart puts the engine back between games. If it were applied, the app would
    /// read "between games -> in play" as a kickoff, run the kickoff refresh, and put
    /// the in-play game back on the panel for one tick. The engine is the tiebreak: it
    /// is already between games, so that tick describes a game it has left.
    #[test]
    fn a_tick_from_a_game_the_engine_has_left_is_stale() {
        let between = GameSnapshot {
            current_period: GamePeriod::BetweenGames,
            ..Default::default()
        };
        let playing = GameSnapshot {
            current_period: GamePeriod::FirstHalf,
            ..Default::default()
        };

        assert_eq!(
            snapshot_transition(&between, &playing, None, GamePeriod::BetweenGames),
            SnapshotTransition::Stale
        );
    }

    /// The same pair with the engine in play is an ordinary kickoff: a real kickoff
    /// always has the engine in play by the time its tick is applied.
    #[test]
    fn a_real_kickoff_is_still_game_started() {
        let between = GameSnapshot {
            current_period: GamePeriod::BetweenGames,
            ..Default::default()
        };
        let playing = GameSnapshot {
            current_period: GamePeriod::FirstHalf,
            ..Default::default()
        };

        assert_eq!(
            snapshot_transition(&between, &playing, None, GamePeriod::FirstHalf),
            SnapshotTransition::GameStarted
        );
    }

    /// The catch-up marker arms come first and deliberately bypass the stale rule,
    /// because the marker is taken under the same lock as its snapshot. A catch-up tick
    /// queued behind a mid-game restart would still be applied; that needs a sleep at
    /// the instant of the tap, and it is accepted.
    #[test]
    fn a_catch_up_is_never_stale() {
        let between = GameSnapshot {
            current_period: GamePeriod::BetweenGames,
            ..Default::default()
        };
        let playing = GameSnapshot {
            current_period: GamePeriod::FirstHalf,
            ..Default::default()
        };

        assert_eq!(
            snapshot_transition(
                &between,
                &playing,
                Some(CatchUp::NewGame),
                GamePeriod::BetweenGames
            ),
            SnapshotTransition::CaughtUpToNewGame
        );
    }

    /// The score-confirmation tick that ended the second half can still be queued
    /// when the operator restarts the game. The restart has already stored a
    /// between-games snapshot, so that tick reads as "between games -> in play"
    /// with the engine between games: stale. The ConfirmScores and
    /// AutoConfirmScores handlers test exactly this before touching the screen,
    /// so an abandoned game never pops up a score page.
    #[test]
    fn a_queued_confirm_scores_tick_after_restart_is_stale() {
        let restarted = GameSnapshot {
            current_period: GamePeriod::BetweenGames,
            ..Default::default()
        };
        let queued = GameSnapshot {
            current_period: GamePeriod::SecondHalf,
            ..Default::default()
        };

        assert_eq!(
            snapshot_transition(&restarted, &queued, None, GamePeriod::BetweenGames),
            SnapshotTransition::Stale
        );
    }

    /// The contrast case the guard must let through: a genuine ConfirmScores tick
    /// whose pause the updater has already ended. The engine is between games by
    /// then, but the app's last stored snapshot is still in play, so the pair is
    /// not stale and the score page must still be raised.
    #[test]
    fn a_confirm_scores_tick_whose_pause_ended_is_not_stale() {
        let playing = GameSnapshot {
            current_period: GamePeriod::SecondHalf,
            ..Default::default()
        };
        let confirm_tick = playing.clone();

        assert_ne!(
            snapshot_transition(&playing, &confirm_tick, None, GamePeriod::BetweenGames),
            SnapshotTransition::Stale
        );
    }
}

#[cfg(test)]
mod live_updates_wiring_tests {
    use super::*;
    use crate::live_updates::{LiveFrame, StatsFrame};
    use crate::portal_manager::SiteAccessKeys;
    use tokio::sync::watch;
    use uwh_common::bundles::BlackWhiteBundle;

    fn event() -> EventId {
        EventId::from_partial("1889-B")
    }

    /// A game in progress, clock stopped, on a real game number.
    fn in_game(black: u8) -> GameSnapshot {
        GameSnapshot {
            current_period: GamePeriod::FirstHalf,
            secs_in_period: 600,
            scores: BlackWhiteBundle { black, white: 1 },
            game_number: "12".to_string(),
            next_game_number: "13".to_string(),
            ..Default::default()
        }
    }

    fn hockey_config() -> Config {
        Config {
            mode: Mode::Hockey6V6,
            ..Default::default()
        }
    }

    fn frame_for(
        config: &Config,
        source: GameSource,
        snapshot: &GameSnapshot,
        running: bool,
    ) -> Option<LiveFrame> {
        let event = event();
        live_frame(&live_inputs(
            config,
            source,
            "https://uwhportal.example",
            Some(&event),
            snapshot,
            running,
            None,
        ))
    }

    /// The sender skips any frame whose site is not the key store's, so the
    /// two must be built by the same expression, byte for byte.
    #[test]
    fn live_frame_site_matches_published_keys() {
        let target = portal_target(Mode::Hockey6V6, true);
        let mut keys = SiteAccessKeys::default();
        keys.publish(published_site(&target), Vec::new());

        let site = published_site(&target);
        let event = event();
        let snapshot = in_game(2);
        let frame = live_frame(&live_inputs(
            &hockey_config(),
            GameSource::Portal,
            &site,
            Some(&event),
            &snapshot,
            false,
            None,
        ))
        .expect("portal hockey with an event must publish a frame");

        assert_eq!(frame.site, keys.site());
    }

    #[test]
    fn portal_hockey_linked_publishes_a_frame() {
        let frame = frame_for(&hockey_config(), GameSource::Portal, &in_game(2), true)
            .expect("portal hockey, linked, must publish");
        assert_eq!(frame.event, event());
        assert_eq!(frame.game, "12");
        assert!(frame.state.clock_running);
    }

    /// A Portal source while the client still points at a custom site sends nothing, even with
    /// everything else in place; the same inputs on the Portal's own site do send.
    #[test]
    fn portal_source_on_custom_site_publishes_nothing() {
        let event = event();
        let snapshot = in_game(2);
        let config = hockey_config();
        let inputs = live_inputs(
            &config,
            GameSource::Portal,
            "https://uwhportal.example",
            Some(&event),
            &snapshot,
            true,
            None,
        );
        assert!(live_frame_for_site(SiteKind::Portal, &inputs).is_some());
        assert_eq!(live_frame_for_site(SiteKind::Custom, &inputs), None);
    }

    #[test]
    fn custom_source_publishes_nothing() {
        assert_eq!(
            frame_for(&hockey_config(), GameSource::Custom, &in_game(2), true),
            None
        );
    }

    /// The frame is built from the engine as it is now, not from a snapshot the app has not yet
    /// caught up to: a message can start or stop play without applying a snapshot.
    #[test]
    fn live_engine_read_follows_the_engine_not_a_stale_snapshot() {
        let mut tm = TournamentManager::new(GameConfig::default());
        let start = Instant::now();
        let before = live_engine_read(&mut tm, start);
        let stale = before.snapshot.expect("a fresh engine has a snapshot");
        assert_eq!(stale.current_period, GamePeriod::BetweenGames);
        assert!(!before.game_clock_running);

        // The engine moves on; the app's snapshot (`stale`) does not.
        tm.start_play_now(start).expect("play starts");
        let read = live_engine_read(&mut tm, start);
        let running = read.game_clock_running;
        let fresh = read.snapshot.expect("a running game has a snapshot");
        assert_eq!(fresh.current_period, GamePeriod::FirstHalf);
        assert!(running);
        let frame = frame_for(&hockey_config(), GameSource::Portal, &fresh, running)
            .expect("portal hockey, linked, must publish");
        assert!(frame.state.clock_running);
        assert_eq!(frame.state.period, GamePeriod::FirstHalf);

        // A halt: the flag and the seconds come from the same read.
        let later = start + Duration::from_secs(3);
        tm.stop_clock(later).expect("clock stops");
        let read = live_engine_read(&mut tm, later + Duration::from_secs(5));
        let halted = read.snapshot.expect("a halted game has a snapshot");
        assert!(!read.game_clock_running);
        assert_eq!(halted.secs_in_period, fresh.secs_in_period - 3);
    }

    /// The whole v3 path from a real engine: a goal and a penalty recorded in the engine reach
    /// the live frame, and the body sent passes every portal rule.
    #[test]
    fn live_frame_from_engine_carries_penalty_and_goal() {
        use crate::live_updates::portal_rule_violations;
        use uwh_common::color::Color;
        use uwh_common::uwhportal::live::LiveGoal;

        let mut tm = TournamentManager::new(GameConfig::default());
        let start = Instant::now();
        tm.start_play_now(start).expect("play starts");
        let goal_at = start + Duration::from_secs(2);
        tm.add_score(Color::Black, 7, goal_at);
        let goal_clock = tm
            .generate_snapshot(goal_at)
            .expect("a running game has a snapshot")
            .secs_in_period;
        tm.start_penalty(
            Color::White,
            4,
            PenaltyKind::OneMinute,
            goal_at,
            Infraction::Unknown,
        )
        .expect("penalty starts");

        let now = goal_at + Duration::from_secs(1);
        let read = live_engine_read(&mut tm, now);
        let snapshot = read
            .snapshot
            .as_ref()
            .expect("a running game has a snapshot");
        assert!(read.game_clock_running);
        let event = event();
        let frame = live_frame(&live_inputs(
            &hockey_config(),
            GameSource::Portal,
            "https://uwhportal.example",
            Some(&event),
            snapshot,
            read.game_clock_running,
            read.details.as_ref(),
        ))
        .expect("portal hockey, linked, must publish");

        assert_eq!(
            frame.state.last_goal,
            Some(LiveGoal {
                team: Color::Black,
                cap: 7,
                clock_seconds: goal_clock,
            })
        );
        let penalties = frame
            .state
            .penalties
            .as_ref()
            .expect("in play, penalties are sent as a list");
        assert_eq!(penalties.len(), 1);
        assert_eq!(penalties[0].team, Color::White);
        assert_eq!(penalties[0].cap, 4);
        assert_eq!(frame.penalty_key.map(|k| k.len()), Some(1));

        let body = serde_json::to_value(&frame.state).expect("the body serialises");
        assert_eq!(portal_rule_violations(&body), Vec::<&str>::new(), "{body}");
    }

    /// When the engine read gives no snapshot, the frame falls back to the app's last snapshot.
    /// Details from this read describe a different moment, so they are dropped: the v3 fields
    /// then go out null rather than pairing a penalty list with a snapshot it does not match.
    #[test]
    fn fallback_snapshot_drops_details() {
        use uwh_common::color::Color;

        let details = LiveDetails {
            recent_goal: Some((Color::Black, 7, 300)),
            penalties: Vec::new(),
            team_timeout: None,
        };
        let applied = in_game(2);

        let failed = LiveEngineRead {
            snapshot: None,
            game_clock_running: false,
            details: Some(details.clone()),
            running_stats: stats("[]", "[]"),
        };
        let (snapshot, got) = failed.snapshot_and_details(&applied);
        assert_eq!(snapshot, &applied);
        assert_eq!(got, None);
        let event = event();
        let frame = live_frame(&live_inputs(
            &hockey_config(),
            GameSource::Portal,
            "https://uwhportal.example",
            Some(&event),
            snapshot,
            false,
            got,
        ))
        .expect("portal hockey, linked, must publish");
        assert_eq!(frame.state.last_goal, None);
        assert_eq!(frame.state.penalties, None);

        // With a fresh snapshot, the details from the same read go with it.
        let fresh = in_game(3);
        let ok = LiveEngineRead {
            snapshot: Some(fresh.clone()),
            game_clock_running: true,
            details: Some(details.clone()),
            running_stats: stats("[]", "[]"),
        };
        let (snapshot, got) = ok.snapshot_and_details(&applied);
        assert_eq!(snapshot, &fresh);
        assert_eq!(got, Some(&details));
    }

    #[test]
    fn live_inputs_give_none_when_setting_off() {
        let config = Config {
            live_updates: false,
            ..hockey_config()
        };
        assert_eq!(
            frame_for(&config, GameSource::Portal, &in_game(2), true),
            None
        );
    }

    /// A goal recorded while the clock is stopped changes the frame at once:
    /// no tick is needed, because the refresh reads the snapshot the score
    /// handler applied.
    #[test]
    fn score_while_stopped_updates_frame() {
        let (tx, mut rx) = watch::channel(None);
        let config = hockey_config();

        assert!(publish_live_frame(
            &tx,
            frame_for(&config, GameSource::Portal, &in_game(2), false)
        ));
        rx.borrow_and_update();

        assert!(publish_live_frame(
            &tx,
            frame_for(&config, GameSource::Portal, &in_game(3), false)
        ));
        assert!(rx.has_changed().unwrap());
        let scores = rx.borrow_and_update().as_ref().unwrap().state.scores;
        assert_eq!(scores.map(|s| s.black), Some(3));
    }

    /// Applying settings with live updates off clears the frame immediately,
    /// with the clock stopped and so no tick to carry it.
    #[test]
    fn turning_off_clears_frame_without_a_tick() {
        let (tx, mut rx) = watch::channel(None);
        let on = hockey_config();
        let off = Config {
            live_updates: false,
            ..hockey_config()
        };

        publish_live_frame(&tx, frame_for(&on, GameSource::Portal, &in_game(2), false));
        assert!(rx.borrow_and_update().is_some());

        assert!(publish_live_frame(
            &tx,
            frame_for(&off, GameSource::Portal, &in_game(2), false)
        ));
        assert!(rx.has_changed().unwrap());
        assert!(rx.borrow_and_update().is_none());
    }

    #[test]
    fn unchanged_frame_does_not_wake_sender() {
        let (tx, mut rx) = watch::channel(None);
        let frame = frame_for(&hockey_config(), GameSource::Portal, &in_game(2), true);

        assert!(publish_live_frame(&tx, frame.clone()));
        rx.borrow_and_update();

        assert!(!publish_live_frame(&tx, frame));
        assert!(!rx.has_changed().unwrap());
    }

    #[test]
    fn no_client_means_no_sender() {
        let keys: SharedAccessKeys = Arc::new(Mutex::new(SiteAccessKeys::default()));
        let (_tx, rx) = watch::channel(None);
        assert!(spawn_live_sender_if_client(None, &keys, rx).is_none());
    }

    /// A degraded start (no client) runs no stats sender either.
    #[test]
    fn no_client_means_no_stats_sender() {
        let keys: SharedAccessKeys = Arc::new(Mutex::new(SiteAccessKeys::default()));
        let (_tx, rx) = watch::channel(None);
        assert!(spawn_stats_sender_if_client(None, &keys, rx).is_none());
    }

    fn stats(body: &str, key: &str) -> RunningStats {
        RunningStats {
            body: body.to_string(),
            key: key.to_string(),
        }
    }

    fn stats_frame_of(list: RunningStats) -> StatsFrame {
        StatsFrame {
            site: "https://uwhportal.example".to_string(),
            event: event(),
            game: "12".to_string(),
            list,
        }
    }

    /// The whole in-play stats path from a real engine: a goal and a still-running penalty
    /// recorded in the engine reach the stats frame, read in the same lock as the live frame.
    #[test]
    fn stats_frame_from_engine_carries_goal_and_running_penalty() {
        use uwh_common::color::Color;

        let mut tm = TournamentManager::new(GameConfig::default());
        tm.set_game_number("12");
        let start = Instant::now();
        tm.start_play_now(start).expect("play starts");
        let goal_at = start + Duration::from_secs(2);
        tm.add_score(Color::Black, 7, goal_at);
        tm.start_penalty(
            Color::White,
            4,
            PenaltyKind::OneMinute,
            goal_at + Duration::from_secs(1),
            Infraction::Unknown,
        )
        .expect("penalty starts");

        let now = goal_at + Duration::from_secs(5);
        let read = live_engine_read(&mut tm, now);
        let snapshot = read
            .snapshot
            .as_ref()
            .expect("a running game has a snapshot");
        let event = event();
        let config = hockey_config();
        let inputs = live_inputs(
            &config,
            GameSource::Portal,
            "https://uwhportal.example",
            Some(&event),
            snapshot,
            read.game_clock_running,
            read.details.as_ref(),
        );
        let list = read
            .fresh_stats()
            .expect("a fresh read carries its running stats");
        let frame = stats_frame_for_site(SiteKind::Portal, &inputs, list)
            .expect("portal hockey, linked, in play, must publish a stats frame");

        // Starting play from between games moves the engine on to the next game: the frame names
        // the game now in play.
        assert_eq!(frame.game, snapshot.game_number);
        assert_eq!(frame.game, "13");
        assert_eq!(frame.event, event);
        let events: Vec<serde_json::Value> =
            serde_json::from_str(&frame.list.body).expect("the body is a JSON array");
        let types: Vec<&str> = events
            .iter()
            .map(|e| e["$type"].as_str().expect("every event has a type"))
            .collect();
        assert_eq!(types, ["goal", "penalty"], "{events:?}");
        let caps: Vec<u64> = events
            .iter()
            .map(|e| {
                e["playerCapNumber"]
                    .as_u64()
                    .expect("every event has a cap")
            })
            .collect();
        assert_eq!(caps, [7, 4]);
    }

    /// When the engine read gives no snapshot, the stats channel is left exactly as it was:
    /// publishing `None` would clear the sender's accepted list and drop a pending retry, and a
    /// new frame would pair this read's list with a snapshot from another moment.
    #[test]
    fn fallback_read_leaves_the_stats_frame_alone() {
        let applied = in_game(2);
        let failed = LiveEngineRead {
            snapshot: None,
            game_clock_running: false,
            details: None,
            running_stats: stats("[new]", "new"),
        };
        assert_eq!(failed.fresh_stats(), None);

        let (tx, mut rx) = watch::channel(Some(stats_frame_of(stats("[old]", "old"))));
        rx.borrow_and_update();

        let (snapshot, details) = failed.snapshot_and_details(&applied);
        let event = event();
        let config = hockey_config();
        let inputs = live_inputs(
            &config,
            GameSource::Portal,
            "https://uwhportal.example",
            Some(&event),
            snapshot,
            failed.game_clock_running,
            details,
        );
        assert!(!refresh_stats_frame(
            &tx,
            SiteKind::Portal,
            &inputs,
            failed.fresh_stats()
        ));
        assert!(!rx.has_changed().unwrap());
        assert_eq!(
            rx.borrow().as_ref().map(|f| f.list.key.as_str()),
            Some("old")
        );

        // With a fresh snapshot, the list from the same read is published.
        let ok = LiveEngineRead {
            snapshot: Some(in_game(3)),
            game_clock_running: true,
            details: None,
            running_stats: stats("[new]", "new"),
        };
        let fresh = ok.fresh_stats();
        assert_eq!(fresh, Some(&stats("[new]", "new")));
        let (snapshot, details) = ok.snapshot_and_details(&applied);
        let inputs = live_inputs(
            &config,
            GameSource::Portal,
            "https://uwhportal.example",
            Some(&event),
            snapshot,
            ok.game_clock_running,
            details,
        );
        assert!(refresh_stats_frame(&tx, SiteKind::Portal, &inputs, fresh));
        assert!(rx.has_changed().unwrap());
        assert_eq!(
            rx.borrow_and_update().as_ref().map(|f| f.list.key.as_str()),
            Some("new")
        );
    }

    /// The body's `occurredOn` times differ on every build, so a body-only change must not wake
    /// the sender: it would hit a failing portal on every message instead of every 15 s.
    #[test]
    fn publish_stats_frame_ignores_body_only_change() {
        let (tx, mut rx) = watch::channel(None);

        assert!(publish_stats_frame(
            &tx,
            Some(stats_frame_of(stats("[t1]", "k")))
        ));
        rx.borrow_and_update();

        assert!(!publish_stats_frame(
            &tx,
            Some(stats_frame_of(stats("[t2]", "k")))
        ));
        assert!(!rx.has_changed().unwrap());

        // A changed list does wake it.
        assert!(publish_stats_frame(
            &tx,
            Some(stats_frame_of(stats("[t3]", "k2")))
        ));
        assert!(rx.has_changed().unwrap());
        assert_eq!(
            rx.borrow_and_update().as_ref().map(|f| f.list.key.as_str()),
            Some("k2")
        );

        // Some -> None and None -> Some are changes; None -> None is not.
        assert!(publish_stats_frame(&tx, None));
        assert!(rx.has_changed().unwrap());
        rx.borrow_and_update();
        assert!(!publish_stats_frame(&tx, None));
        assert!(!rx.has_changed().unwrap());
        assert!(publish_stats_frame(
            &tx,
            Some(stats_frame_of(stats("[t3]", "k2")))
        ));
        assert!(rx.has_changed().unwrap());
    }

    /// A Portal source while the client still points at a custom site sends no stats, even with
    /// everything else in place; the same inputs on the Portal's own site do.
    #[test]
    fn stats_frame_blocked_when_site_does_not_serve_source() {
        let event = event();
        let snapshot = in_game(2);
        let config = hockey_config();
        let inputs = live_inputs(
            &config,
            GameSource::Portal,
            "https://uwhportal.example",
            Some(&event),
            &snapshot,
            true,
            None,
        );
        let list = stats("[]", "[]");
        assert!(stats_frame_for_site(SiteKind::Portal, &inputs, &list).is_some());
        assert_eq!(stats_frame_for_site(SiteKind::Custom, &inputs, &list), None);
    }
}

#[cfg(test)]
mod portal_attention_tests {
    use super::*;

    /// A stats-pending row opens the same Retry / Discard page a stuck row
    /// does, so the operator can discard it. Before this, the tap fired a
    /// stats retry on the spot and there was no way to remove the item.
    #[test]
    fn a_stats_pending_row_opens_the_attention_page() {
        assert_eq!(
            portal_row_tap_outcome(false, true),
            PortalRowTapOutcome::OpenAttention
        );
    }

    #[test]
    fn a_stuck_row_opens_the_attention_page() {
        assert_eq!(
            portal_row_tap_outcome(true, false),
            PortalRowTapOutcome::OpenAttention
        );
    }

    #[test]
    fn a_young_score_row_retries_at_once() {
        assert_eq!(
            portal_row_tap_outcome(false, false),
            PortalRowTapOutcome::RetryNow
        );
    }

    /// Retry on a stats item resends the stats only. Force-submitting would
    /// resend the already-accepted score with `force` set.
    #[test]
    fn retry_on_a_stats_item_sends_stats_only() {
        assert_eq!(attention_retry(true), AttentionRetry::StatsOnly);
    }

    #[test]
    fn retry_on_a_score_item_force_submits() {
        assert_eq!(attention_retry(false), AttentionRetry::ForceScore);
    }
}

#[cfg(test)]
mod screen_kind_tests {
    use super::*;

    fn penalty_keypad(number: u32) -> AppState {
        AppState::KeypadPage(
            KeypadPage::Penalty(
                None,
                Color::Black,
                PenaltyKind::OneMinute,
                Infraction::Unknown,
            ),
            number,
        )
    }

    fn same_kind(a: AppState, b: AppState) {
        assert_eq!(screen_kind(&a), screen_kind(&b), "{a:?} vs {b:?}");
    }

    fn different_kind(a: AppState, b: AppState) {
        assert_ne!(screen_kind(&a), screen_kind(&b), "{a:?} vs {b:?}");
    }

    fn item(game_number: &str) -> ItemId {
        ItemId {
            event_id: "event".to_string(),
            game_number: game_number.to_string(),
        }
    }

    #[test]
    fn contents_do_not_change_the_kind() {
        // Keypad: the typed number.
        same_kind(penalty_keypad(7), penalty_keypad(42));
        // Settings pages: the remotes page's selection and listening flag, and
        // the custom-site page's error flag.
        same_kind(
            AppState::EditGameConfig(ConfigPage::Remotes(0, false)),
            AppState::EditGameConfig(ConfigPage::Remotes(2, true)),
        );
        same_kind(
            AppState::EditGameConfig(ConfigPage::CustomSite(false)),
            AppState::EditGameConfig(ConfigPage::CustomSite(true)),
        );
        // Keypad: the selected colour, kind and infraction.
        same_kind(
            penalty_keypad(7),
            AppState::KeypadPage(
                KeypadPage::Penalty(
                    Some((Color::White, 3)),
                    Color::White,
                    PenaltyKind::TwoMinute,
                    Infraction::OutOfBounds,
                ),
                7,
            ),
        );
        // TimeEdit: its durations.
        same_kind(
            AppState::TimeEdit(false, Duration::from_secs(10), None),
            AppState::TimeEdit(true, Duration::from_secs(99), Some(Duration::from_secs(5))),
        );
        // ScoreEdit: the scores.
        same_kind(
            AppState::ScoreEdit {
                scores: BlackWhiteBundle { black: 0, white: 0 },
            },
            AppState::ScoreEdit {
                scores: BlackWhiteBundle { black: 3, white: 5 },
            },
        );
        // Overviews: their scroll indices.
        same_kind(
            AppState::PenaltyOverview(BlackWhiteBundle { black: 0, white: 0 }),
            AppState::PenaltyOverview(BlackWhiteBundle { black: 2, white: 4 }),
        );
        same_kind(
            AppState::WarningOverview(BlackWhiteBundle { black: 0, white: 0 }),
            AppState::WarningOverview(BlackWhiteBundle { black: 1, white: 3 }),
        );
        same_kind(
            AppState::FoulOverview(OptColorBundle {
                black: 0,
                equal: 0,
                white: 0,
            }),
            AppState::FoulOverview(OptColorBundle {
                black: 1,
                equal: 2,
                white: 3,
            }),
        );
        // ParameterEditor: the duration and the staged flag.
        same_kind(
            AppState::ParameterEditor(LengthParameter::Half, Duration::from_secs(600), false),
            AppState::ParameterEditor(LengthParameter::Half, Duration::from_secs(900), true),
        );
        // ParameterList: the scroll index.
        same_kind(
            AppState::ParameterList(ListableParameter::Event, 0),
            AppState::ParameterList(ListableParameter::Event, 5),
        );
        // PortalDetailPage: the scroll index.
        same_kind(
            AppState::PortalDetailPage { scroll_index: 0 },
            AppState::PortalDetailPage { scroll_index: 8 },
        );
        // PortalAttentionAction: the item and `discard_armed`.
        same_kind(
            AppState::PortalAttentionAction {
                item_id: item("1"),
                discard_armed: false,
            },
            AppState::PortalAttentionAction {
                item_id: item("2"),
                discard_armed: true,
            },
        );
        // Updates: the update state.
        same_kind(
            AppState::Updates {
                state: UpdateUiState::Checking,
                backup_available: false,
            },
            AppState::Updates {
                state: UpdateUiState::Downloading,
                backup_available: true,
            },
        );
        // ConfirmationPage: the payload.
        same_kind(
            AppState::ConfirmationPage(ConfirmationKind::Error("one".to_string())),
            AppState::ConfirmationPage(ConfirmationKind::Error("two".to_string())),
        );
    }

    #[test]
    fn type_changes_the_kind() {
        different_kind(
            AppState::EditGameConfig(ConfigPage::Remotes(0, false)),
            AppState::EditGameConfig(ConfigPage::CustomSite(false)),
        );
        different_kind(
            penalty_keypad(7),
            AppState::KeypadPage(
                KeypadPage::WarningAdd {
                    origin: None,
                    color: Color::Black,
                    infraction: Infraction::Unknown,
                    team_warning: false,
                    ret_to_overview: false,
                },
                7,
            ),
        );
        different_kind(
            AppState::EditGameConfig(ConfigPage::Main),
            AppState::EditGameConfig(ConfigPage::Game),
        );
        different_kind(
            AppState::ScoreEdit {
                scores: BlackWhiteBundle { black: 1, white: 1 },
            },
            AppState::ConfirmScores,
        );
        different_kind(
            AppState::ParameterEditor(LengthParameter::Half, Duration::from_secs(600), false),
            AppState::ParameterEditor(LengthParameter::HalfTime, Duration::from_secs(600), false),
        );
        different_kind(
            AppState::ConfirmationPage(ConfirmationKind::Error("x".to_string())),
            AppState::ConfirmationPage(ConfirmationKind::RestartGame),
        );
        different_kind(AppState::MainPage, AppState::ConfirmScores);
    }
}

#[cfg(test)]
mod untag_tests {
    use super::*;

    /// `m` tagged with the kind of screen `on` shows, as `view()` will tag it.
    fn tap(on: &AppState, m: Message) -> Message {
        Message::Tap {
            screen: screen_kind(on),
            message: Box::new(m),
        }
    }

    fn scores() -> BlackWhiteBundle<u8> {
        BlackWhiteBundle { black: 2, white: 1 }
    }

    fn penalty_keypad(number: u32) -> AppState {
        AppState::KeypadPage(
            KeypadPage::Penalty(
                None,
                Color::Black,
                PenaltyKind::OneMinute,
                Infraction::Unknown,
            ),
            number,
        )
    }

    fn warning_keypad() -> AppState {
        AppState::KeypadPage(
            KeypadPage::WarningAdd {
                origin: None,
                color: Color::Black,
                infraction: Infraction::Unknown,
                team_warning: false,
                ret_to_overview: false,
            },
            7,
        )
    }

    fn foul_keypad() -> AppState {
        AppState::KeypadPage(
            KeypadPage::FoulAdd {
                origin: None,
                color: Some(Color::Black),
                infraction: Infraction::Unknown,
                ret_to_overview: false,
            },
            7,
        )
    }

    fn add_goal_page() -> AppState {
        AppState::KeypadPage(
            KeypadPage::AddScore {
                color: Some(Color::Black),
                team_score: false,
                confirming: false,
            },
            7,
        )
    }

    fn time_edit(secs: u64) -> AppState {
        AppState::TimeEdit(false, Duration::from_secs(secs), None)
    }

    fn change_time() -> Message {
        Message::ChangeTime {
            increase: true,
            secs: 1,
            timeout: false,
        }
    }

    #[test]
    fn late_keypad_taps_are_dropped() {
        let messages = [
            Message::PenaltyEditComplete {
                canceled: false,
                deleted: false,
            },
            Message::ChangeKind(PenaltyKind::TwoMinute),
            Message::ChangeInfraction(Infraction::OutOfBounds),
            Message::WarningEditComplete {
                canceled: false,
                deleted: false,
                ret_to_overview: false,
            },
            Message::FoulEditComplete {
                canceled: false,
                deleted: false,
                ret_to_overview: false,
            },
        ];
        for keypad in [penalty_keypad(7), warning_keypad(), foul_keypad()] {
            for message in messages.clone() {
                let tagged = tap(&keypad, message);
                assert_eq!(
                    untag(tagged.clone(), screen_kind(&AppState::ConfirmScores)),
                    None,
                    "{tagged:?}"
                );
            }
        }
    }

    #[test]
    fn late_keypad_cancel_is_dropped() {
        let cancels = [
            (
                penalty_keypad(7),
                Message::PenaltyEditComplete {
                    canceled: true,
                    deleted: false,
                },
            ),
            (
                warning_keypad(),
                Message::WarningEditComplete {
                    canceled: true,
                    deleted: false,
                    ret_to_overview: false,
                },
            ),
            (
                foul_keypad(),
                Message::FoulEditComplete {
                    canceled: true,
                    deleted: false,
                    ret_to_overview: false,
                },
            ),
        ];
        for (keypad, cancel) in cancels {
            let tagged = tap(&keypad, cancel);
            assert_eq!(
                untag(tagged.clone(), screen_kind(&AppState::ConfirmScores)),
                None,
                "{tagged:?}"
            );
        }
    }

    #[test]
    fn late_time_change_is_dropped() {
        assert_eq!(
            untag(
                tap(&time_edit(60), change_time()),
                screen_kind(&AppState::MainPage)
            ),
            None
        );
        assert_eq!(
            untag(
                tap(&time_edit(60), change_time()),
                screen_kind(&AppState::ParameterEditor(
                    LengthParameter::Half,
                    Duration::from_secs(600),
                    false
                ))
            ),
            None
        );
    }

    #[test]
    fn late_digit_onto_another_keypad_is_dropped() {
        let team_timeouts =
            AppState::KeypadPage(KeypadPage::TeamTimeouts(Duration::from_secs(60), false), 1);
        assert_eq!(
            untag(
                tap(
                    &penalty_keypad(7),
                    Message::KeypadButtonPress(KeypadButton::One)
                ),
                screen_kind(&team_timeouts)
            ),
            None
        );
    }

    #[test]
    fn late_colour_tap_is_dropped() {
        assert_eq!(
            untag(
                tap(&penalty_keypad(7), Message::ChangeColor(Some(Color::White))),
                screen_kind(&AppState::MainPage)
            ),
            None
        );
    }

    #[test]
    fn releases_are_never_dropped() {
        for release in [
            Message::AlarmReleased,
            Message::TimeoutReviveReleased(Color::White),
        ] {
            assert_eq!(
                untag(
                    tap(&AppState::MainPage, release.clone()),
                    screen_kind(&AppState::ConfirmScores)
                ),
                Some(release)
            );
        }
    }

    #[test]
    fn same_kind_tap_passes() {
        let press = Message::KeypadButtonPress(KeypadButton::One);
        assert_eq!(
            untag(
                tap(&penalty_keypad(7), press.clone()),
                screen_kind(&penalty_keypad(72))
            ),
            Some(press)
        );
    }

    #[test]
    fn untagged_messages_pass() {
        let event = EventId::from_full("events/123").unwrap();
        let schedule = Schedule {
            event_id: event.clone(),
            games: Default::default(),
            non_game_entries: Vec::new(),
            groups: Vec::new(),
            timing_rules: Vec::new(),
            standings_order: None,
            final_results_order: None,
            referees_by_game_number: None,
        };
        let messages = [
            Message::NewSnapshot(TickUpdate {
                snapshot: GameSnapshot::default(),
                caught_up: None,
            }),
            Message::PortalUiTick,
            Message::RecvSchedule(event, schedule, 0),
        ];
        for now_on in [
            AppState::MainPage,
            AppState::ConfirmScores,
            penalty_keypad(7),
        ] {
            for message in messages.clone() {
                assert_eq!(untag(message.clone(), screen_kind(&now_on)), Some(message));
            }
        }
    }

    #[test]
    fn tagged_apply_comes_out_as_apply() {
        let out = untag(
            tap(
                &time_edit(60),
                Message::TimeEditComplete { canceled: false },
            ),
            screen_kind(&AppState::TimeEdit(
                true,
                Duration::from_secs(5),
                Some(Duration::from_secs(30)),
            )),
        );
        assert_eq!(out, Some(Message::TimeEditComplete { canceled: false }));
        assert!(matches!(out, Some(Message::TimeEditComplete { .. })));
    }

    /// Every case of the old per-message list of late-tap checks, which this guard
    /// replaced: the same message, tagged with the screen it was drawn on,
    /// arriving on the screen the app has moved to.
    #[test]
    fn old_list_cases_still_dropped() {
        let dropped = |old: &AppState, message: Message, new: &AppState| {
            let tagged = tap(old, message);
            assert_eq!(
                untag(tagged.clone(), screen_kind(new)),
                None,
                "{tagged:?} onto {new:?}"
            );
        };
        let passed = |old: &AppState, message: Message, new: &AppState| {
            let tagged = tap(old, message.clone());
            assert_eq!(
                untag(tagged.clone(), screen_kind(new)),
                Some(message),
                "{tagged:?} onto {new:?}"
            );
        };
        let score_edit = AppState::ScoreEdit { scores: scores() };

        // confirmation_after_the_window_closed_is_dropped, the second half of a double tap
        // included
        for message in [
            Message::ConfirmFinalScore { tie: true },
            Message::ConfirmFinalScore { tie: false },
            Message::AddGoalInConfirm,
            Message::ChangeScore {
                color: Color::White,
                increase: true,
            },
        ] {
            dropped(
                &AppState::ConfirmScores,
                message.clone(),
                &AppState::MainPage,
            );
            passed(&AppState::ConfirmScores, message, &AppState::ConfirmScores);
        }

        // stale_add_goal_cancel_does_not_leave_the_confirm_screen
        for canceled in [true, false] {
            dropped(
                &add_goal_page(),
                Message::AddScoreComplete { canceled },
                &AppState::ConfirmScores,
            );
        }

        // repeat_score_edit_done_is_dropped
        let done = Message::ScoreEditComplete { canceled: false };
        dropped(&score_edit, done.clone(), &AppState::MainPage);
        dropped(&score_edit, done, &AppState::ConfirmScores);

        // first_tap_on_its_own_screen_passes
        passed(
            &score_edit,
            Message::ScoreEditComplete { canceled: false },
            &score_edit,
        );
        for canceled in [true, false] {
            passed(
                &add_goal_page(),
                Message::AddScoreComplete { canceled },
                &add_goal_page(),
            );
        }

        // edit_taps_after_the_screen_changed_are_dropped
        dropped(
            &score_edit,
            Message::ChangeScore {
                color: Color::White,
                increase: true,
            },
            &AppState::ConfirmScores,
        );
        for message in [
            Message::KeypadButtonPress(KeypadButton::One),
            Message::SelectPlayerNumber(7),
            Message::ChangeColor(Some(Color::White)),
        ] {
            dropped(&add_goal_page(), message, &AppState::ConfirmScores);
        }
        dropped(
            &time_edit(60),
            Message::TimeEditComplete { canceled: false },
            &AppState::ConfirmScores,
        );

        // edit_taps_on_their_own_screen_pass
        passed(
            &score_edit,
            Message::ChangeScore {
                color: Color::White,
                increase: true,
            },
            &score_edit,
        );
        for message in [
            Message::KeypadButtonPress(KeypadButton::One),
            Message::SelectPlayerNumber(7),
            Message::ChangeColor(Some(Color::White)),
        ] {
            passed(&add_goal_page(), message, &add_goal_page());
        }
        passed(
            &AppState::TimeEdit(true, Duration::from_secs(60), None),
            Message::TimeEditComplete { canceled: true },
            &AppState::TimeEdit(true, Duration::from_secs(60), None),
        );

        // other_messages_are_never_gated: untagged, they pass anywhere.
        for message in [Message::NoAction, Message::CancelTimeout] {
            assert_eq!(
                untag(message.clone(), screen_kind(&AppState::MainPage)),
                Some(message)
            );
        }
    }

    #[test]
    fn tap_repeatability_follows_inner() {
        let page = penalty_keypad(7);
        let repeatable = Message::KeypadButtonPress(KeypadButton::One);
        let not_repeatable = Message::PenaltyEditComplete {
            canceled: false,
            deleted: false,
        };
        assert!(repeatable.is_repeatable());
        assert!(tap(&page, repeatable).is_repeatable());
        assert!(!not_repeatable.is_repeatable());
        assert!(!tap(&page, not_repeatable).is_repeatable());
    }

    #[test]
    fn tap_equality() {
        let press = Message::KeypadButtonPress(KeypadButton::One);
        assert_eq!(
            tap(&penalty_keypad(7), press.clone()),
            tap(&penalty_keypad(42), press.clone())
        );
        assert_ne!(
            tap(&penalty_keypad(7), press.clone()),
            tap(&add_goal_page(), press.clone())
        );
        assert_ne!(
            tap(&penalty_keypad(7), press.clone()),
            tap(
                &penalty_keypad(7),
                Message::KeypadButtonPress(KeypadButton::Two)
            )
        );
        assert_ne!(tap(&penalty_keypad(7), press.clone()), press);
    }

    #[test]
    fn timeout_change_after_timeout_ended_has_no_target() {
        let mut g = Duration::from_secs(300);
        let t = Duration::from_secs(45);

        assert!(time_edit_target(&mut g, &mut None, true).is_none());

        let mut timeout = Some(t);
        let (dur, large_max) =
            time_edit_target(&mut g, &mut timeout, true).expect("a running timeout is a target");
        assert_eq!(*dur, t);
        assert!(!large_max);

        let mut no_timeout = None;
        let (dur, large_max) = time_edit_target(&mut g, &mut no_timeout, false)
            .expect("the game clock is always a target");
        assert_eq!(*dur, Duration::from_secs(300));
        assert!(large_max);
    }

    #[test]
    fn team_timeout_plus_stops_at_the_limit() {
        let max = Duration::from_secs(5999);
        let limit = Some(60);
        assert_eq!(
            changed_time(Duration::from_secs(10), true, 60, max, limit),
            Duration::from_secs(60)
        );
        assert_eq!(
            changed_time(Duration::from_secs(45), true, 60, max, limit),
            Duration::from_secs(60)
        );
        assert_eq!(
            changed_time(Duration::from_secs(45), true, 15, max, limit),
            Duration::from_secs(60)
        );
        assert_eq!(
            changed_time(Duration::from_millis(45_400), true, 15, max, limit),
            Duration::from_millis(60_400)
        );
        assert_eq!(
            changed_time(Duration::from_secs(46), true, 15, max, limit),
            Duration::from_secs(60)
        );
        assert_eq!(
            changed_time(Duration::from_millis(60_400), true, 1, max, limit),
            Duration::from_millis(60_400)
        );
        // A 3:00 length: each +1:00 still adds a minute until the last one.
        let three = Some(180);
        let mut t = Duration::from_secs(10);
        for want in [70, 130, 180, 180] {
            t = changed_time(t, true, 60, max, three);
            assert_eq!(t, Duration::from_secs(want));
        }
    }

    #[test]
    fn only_a_team_timeout_edit_is_capped() {
        let len = Duration::from_secs(90);
        assert_eq!(team_timeout_edit_limit(true, true, len), Some(90));
        assert_eq!(team_timeout_edit_limit(true, false, len), None);
        assert_eq!(team_timeout_edit_limit(false, true, len), None);
        assert_eq!(team_timeout_edit_limit(false, false, len), None);
    }

    #[test]
    fn minus_still_works_above_the_limit() {
        let max = Duration::from_secs(5999);
        let limit = Some(60);
        assert_eq!(
            changed_time(Duration::from_secs(90), false, 15, max, limit),
            Duration::from_secs(75)
        );
        assert_eq!(
            changed_time(Duration::from_secs(90), true, 1, max, limit),
            Duration::from_secs(90)
        );
    }

    #[test]
    fn no_limit_matches_todays_arithmetic() {
        let max = Duration::from_secs(5999);
        assert_eq!(
            changed_time(Duration::from_secs(45), true, 60, max, None),
            Duration::from_secs(105)
        );
        assert_eq!(
            changed_time(Duration::from_secs(5990), true, 60, max, None),
            Duration::from_secs(5999)
        );
        assert_eq!(
            changed_time(Duration::from_millis(500), false, 60, max, None),
            Duration::from_micros(1)
        );
    }
}

#[cfg(test)]
mod done_gate_tests {
    use super::*;

    /// Live settings, in the editor's shape, as `live_editable_settings` builds them.
    fn live() -> EditableSettings {
        EditableSettings::default()
    }

    #[test]
    fn unapplied_sound_edit_hides_done() {
        let live = live();
        let mut edited = live.clone();
        edited.sound.whistle_enabled = !live.sound.whistle_enabled;
        // First entry to Sound snapshots the edits, so an edit left unapplied
        // earlier is in the snapshot and the page reports no changes...
        let entry = page_snapshot(ConfigPage::Sound, &edited);
        assert!(!page_has_changes(
            ConfigPage::Sound,
            &edited,
            entry.as_ref()
        ));
        // ...yet the whistle change is not live, so DONE must not show.
        assert!(!page_matches_live(ConfigPage::Sound, &edited, live));
    }

    #[test]
    fn untouched_page_matches_live() {
        let live = live();
        let edited = live.clone();
        for page in [
            ConfigPage::Game,
            ConfigPage::App,
            ConfigPage::Display,
            ConfigPage::Sound,
        ] {
            assert!(page_matches_live(page, &edited, live.clone()), "{page:?}");
        }
    }

    #[test]
    fn unapplied_game_edit_hides_done() {
        let live = live();
        let mut edited = live.clone();
        edited.current_court = Some(String::from("Court 2"));
        assert_ne!(edited.current_court, live.current_court);
        // First entry to Game snapshots the edits, so an edit left unapplied
        // earlier is in the snapshot.
        let entry = page_snapshot(ConfigPage::Game, &edited);
        assert!(!page_has_changes(ConfigPage::Game, &edited, entry.as_ref()));
        assert!(!page_matches_live(ConfigPage::Game, &edited, live));
    }

    #[test]
    fn returning_to_sound_keeps_an_unapplied_edit_pending() {
        let live = live();
        let mut edited = live.clone();
        edited.sound.whistle_enabled = !live.sound.whistle_enabled;
        let entry = snapshot_in_use(ConfigPage::Sound, live.clone(), &edited);
        assert!(page_has_changes(ConfigPage::Sound, &edited, entry.as_ref()));
        entry.unwrap().revert_into(&mut edited);
        assert_eq!(edited.sound.whistle_enabled, live.sound.whistle_enabled);
    }

    #[test]
    fn returning_to_game_keeps_an_unapplied_edit_pending() {
        let live = live();
        let mut edited = live.clone();
        edited.current_court = Some(String::from("Court 2"));
        let entry = snapshot_in_use(ConfigPage::Game, live.clone(), &edited);
        assert!(page_has_changes(ConfigPage::Game, &edited, entry.as_ref()));
        entry.unwrap().revert_into(&mut edited);
        assert_eq!(edited.current_court, live.current_court);
    }

    fn schedule_for(event: &EventId) -> Schedule {
        Schedule {
            event_id: event.clone(),
            games: Default::default(),
            non_game_entries: vec![],
            groups: vec![],
            timing_rules: vec![],
            standings_order: None,
            final_results_order: None,
            referees_by_game_number: None,
        }
    }

    #[test]
    fn cancel_keeps_a_schedule_that_arrived_with_the_page_open() {
        let event = EventId::from_partial("evt-A");
        let schedule = schedule_for(&event);
        for page in [ConfigPage::Game, ConfigPage::App] {
            let mut edited = live();
            edited.current_event_id = Some(event.clone());
            edited.schedule = None;
            let mut entry = page_snapshot(page, &edited).unwrap();

            edited.schedule = Some(schedule.clone());
            entry.schedule_arrived(&event, &schedule);
            assert!(
                !page_has_changes(page, &edited, Some(&entry)),
                "the operator changed nothing on {page:?}"
            );
            entry.revert_into(&mut edited);
            assert_eq!(edited.schedule, Some(schedule.clone()), "{page:?}");
        }
    }

    #[test]
    fn a_schedule_for_another_event_is_not_what_cancel_goes_back_to() {
        let mut edited = live();
        edited.current_event_id = Some(EventId::from_partial("evt-A"));
        edited.schedule = None;
        let mut entry = page_snapshot(ConfigPage::Game, &edited).unwrap();
        let other = EventId::from_partial("evt-B");
        entry.schedule_arrived(&other, &schedule_for(&other));
        entry.revert_into(&mut edited);
        assert_eq!(edited.schedule, None);
    }

    #[test]
    fn sub_page_commit_alone_leaves_the_parent_unchanged() {
        let mut live2 = live();
        live2.sound.buzzer_sound = BuzzerSound::Whoop;
        assert_ne!(live2.sound.buzzer_sound, live().sound.buzzer_sound);
        let edited = live2.clone();
        let entry = snapshot_in_use(ConfigPage::Sound, live2.clone(), &edited);
        assert!(!page_has_changes(
            ConfigPage::Sound,
            &edited,
            entry.as_ref()
        ));

        let mut live3 = live();
        live3.source = GameSource::Custom;
        let edited = live3.clone();
        let entry = snapshot_in_use(ConfigPage::Game, live3.clone(), &edited);
        assert!(!page_has_changes(ConfigPage::Game, &edited, entry.as_ref()));
    }

    #[test]
    fn cancel_after_a_source_switch_keeps_the_new_source() {
        let mut live = live();
        live.source = GameSource::Custom;
        // Stale game number of the old site; no schedule loaded yet.
        live.game_number = String::from("27");
        live.schedule = None;
        let mut edited = live.clone();
        edited.current_court = Some(String::from("Court 2"));
        edited.game_number = String::new();
        let entry = snapshot_in_use(ConfigPage::Game, live.clone(), &edited);
        entry.unwrap().revert_into(&mut edited);
        assert_eq!(edited.source, GameSource::Custom);
        assert_eq!(edited.current_court, live.current_court);
        assert_eq!(edited.game_number, String::new());
    }

    #[test]
    fn cancel_after_a_site_change_does_not_restore_the_old_game() {
        let mut live = live();
        live.source = GameSource::Custom;
        live.current_event_id = Some(EventId::from_full("events/new-site-event").unwrap());
        live.schedule = None;
        live.game_number = String::from("27");
        let mut edited = live.clone();
        edited.game_number = String::new();
        let entry = snapshot_in_use(ConfigPage::Game, live.clone(), &edited);
        assert!(!page_has_changes(ConfigPage::Game, &edited, entry.as_ref()));
        entry.unwrap().revert_into(&mut edited);
        assert_eq!(edited.game_number, String::new());
    }

    #[test]
    fn manual_game_number_stays_in_the_snapshot() {
        let mut live = live();
        live.source = GameSource::Manual;
        live.game_number = String::from("4");
        let mut edited = live.clone();
        edited.game_number = String::from("9");
        let entry = snapshot_in_use(ConfigPage::Game, live.clone(), &edited);
        assert!(page_has_changes(ConfigPage::Game, &edited, entry.as_ref()));
        entry.unwrap().revert_into(&mut edited);
        assert_eq!(edited.game_number, "4");
    }

    fn schedule() -> Schedule {
        Schedule {
            event_id: EventId::from_full("events/22-B").unwrap(),
            games: Default::default(),
            non_game_entries: Vec::new(),
            groups: Vec::new(),
            timing_rules: Vec::new(),
            standings_order: None,
            final_results_order: None,
            referees_by_game_number: None,
        }
    }

    #[test]
    fn an_applied_games_lengths_are_not_an_edit() {
        let mut live = live();
        live.source = GameSource::Custom;
        live.schedule = Some(schedule());
        live.current_court = Some(String::from("Court 1"));
        live.game_number = String::from("12");
        let mut edited = live.clone();
        live.config.half_play_duration += Duration::from_secs(60);
        assert_ne!(edited.config, live.config);
        let kept = edited.config.clone();
        let entry = snapshot_in_use(ConfigPage::Game, live.clone(), &edited);
        assert!(!page_has_changes(ConfigPage::Game, &edited, entry.as_ref()));
        entry.unwrap().revert_into(&mut edited);
        assert_eq!(edited.config, kept);
        assert_ne!(edited.config, live.config);
    }

    #[test]
    fn a_manual_length_edit_stays_pending() {
        let mut live = live();
        live.source = GameSource::Manual;
        let mut edited = live.clone();
        edited.config.half_play_duration += Duration::from_secs(60);
        let entry = snapshot_in_use(ConfigPage::Game, live.clone(), &edited);
        assert!(page_has_changes(ConfigPage::Game, &edited, entry.as_ref()));
        entry.unwrap().revert_into(&mut edited);
        assert_eq!(edited.config, live.config);
    }

    #[test]
    fn a_site_change_with_its_schedule_loaded_does_not_restore_the_old_game() {
        let mut live = live();
        live.source = GameSource::Custom;
        live.current_event_id = Some(EventId::from_full("events/new-site-event").unwrap());
        live.schedule = Some(schedule());
        live.current_court = None;
        live.game_number = String::from("27");
        let mut edited = live.clone();
        edited.game_number = String::new();
        let entry = snapshot_in_use(ConfigPage::Game, live.clone(), &edited);
        assert!(!page_has_changes(ConfigPage::Game, &edited, entry.as_ref()));
        entry.unwrap().revert_into(&mut edited);
        assert_eq!(edited.game_number, String::new());
    }

    #[test]
    fn a_left_over_number_settings_opened_on_is_not_an_edit() {
        for schedule in [None, Some(schedule())] {
            let mut live = live();
            live.source = GameSource::Custom;
            live.schedule = schedule;
            live.current_court = None;
            live.game_number = String::from("27");
            let edited = live.clone();
            let entry = snapshot_in_use(ConfigPage::Game, live.clone(), &edited);
            assert!(!page_has_changes(ConfigPage::Game, &edited, entry.as_ref()));
        }
    }

    #[test]
    fn cancel_drops_a_picked_game_when_none_was_in_use() {
        let mut live = live();
        live.source = GameSource::Custom;
        live.schedule = Some(schedule());
        live.current_court = None;
        live.game_number = String::from("27");
        let mut edited = live.clone();
        edited.current_court = Some(String::from("Court 2"));
        edited.game_number = String::from("12");
        let entry = snapshot_in_use(ConfigPage::Game, live.clone(), &edited);
        assert!(page_has_changes(ConfigPage::Game, &edited, entry.as_ref()));
        entry.unwrap().revert_into(&mut edited);
        assert_eq!(edited.current_court, None);
        assert_eq!(edited.game_number, String::new());
    }

    #[test]
    fn done_shows_after_applying_a_game_with_other_lengths() {
        let mut live = live();
        live.source = GameSource::Custom;
        live.schedule = Some(schedule());
        live.current_court = Some(String::from("Court 1"));
        live.game_number = String::from("12");
        let mut edited = live.clone();
        live.config.half_play_duration += Duration::from_secs(60);
        assert_ne!(edited.config, live.config);
        assert!(page_matches_live(ConfigPage::Game, &edited, live.clone()));
        // An unapplied pick on that same page still hides DONE.
        edited.game_number = String::from("13");
        assert!(!page_matches_live(ConfigPage::Game, &edited, live));
    }

    #[test]
    fn done_shows_after_a_site_change_with_a_left_over_game_number() {
        for schedule in [None, Some(schedule())] {
            let mut live = live();
            live.source = GameSource::Custom;
            live.schedule = schedule;
            live.current_court = None;
            live.game_number = String::from("27");
            let mut edited = live.clone();
            edited.game_number = String::new();
            assert!(page_matches_live(ConfigPage::Game, &edited, live.clone()));
            // A court picked and not applied still hides DONE.
            edited.current_court = Some(String::from("Court 2"));
            assert!(!page_matches_live(ConfigPage::Game, &edited, live));
        }
    }

    #[test]
    fn an_unapplied_manual_length_hides_done() {
        let mut live = live();
        live.source = GameSource::Manual;
        let mut edited = live.clone();
        edited.config.half_play_duration += Duration::from_secs(60);
        assert!(!page_matches_live(ConfigPage::Game, &edited, live));
    }

    #[test]
    fn pages_without_fields_never_match_live() {
        let live = live();
        for page in [ConfigPage::Main, ConfigPage::User] {
            assert!(!page_matches_live(page, &live, live.clone()), "{page:?}");
        }
    }
}

#[cfg(test)]
mod home_page_tests {
    use super::*;

    #[test]
    fn beep_test_opens_on_its_own_page() {
        assert!(matches!(home_page(Mode::BeepTest), AppState::BeepTestPage));
    }

    #[test]
    fn games_open_on_the_main_page() {
        for mode in [Mode::Hockey6V6, Mode::Hockey3V3, Mode::Rugby] {
            assert!(matches!(home_page(mode), AppState::MainPage), "{mode:?}");
        }
    }
}

#[cfg(test)]
mod settings_page_or_home_tests {
    use super::*;

    #[test]
    fn with_settings_open_the_page_is_returned() {
        for mode in [Mode::Hockey6V6, Mode::Hockey3V3, Mode::Rugby] {
            assert!(
                matches!(
                    settings_page_or_home(ConfigPage::App, true, mode),
                    AppState::EditGameConfig(ConfigPage::App)
                ),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn with_settings_closed_no_settings_page_is_opened() {
        for mode in [Mode::Hockey6V6, Mode::Hockey3V3, Mode::Rugby] {
            assert!(
                matches!(
                    settings_page_or_home(ConfigPage::App, false, mode),
                    AppState::MainPage
                ),
                "{mode:?}"
            );
        }
        assert!(matches!(
            settings_page_or_home(ConfigPage::App, false, Mode::BeepTest),
            AppState::BeepTestPage
        ));
    }
}
