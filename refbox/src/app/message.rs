use super::{
    fl,
    languages::Language,
    offline_recovery::{EventFetch, TokenStatus},
};
use crate::{
    config::{BeepTestPreset, GameSource},
    portal_manager::{ItemId, PortalEvent},
    sound_controller::{BuzzerSound, RemoteId},
    tournament_manager::{CatchUp, SharedGame, penalty::PenaltyKind},
};
use tokio::{sync::mpsc::Sender, time::Duration};
use uwh_common::{
    color::Color as GameColor,
    game_snapshot::{GameSnapshot, Infraction},
    uwhportal::{
        PortalTokenResponse,
        schedule::{Event, EventId, Schedule, TeamId, TeamList},
    },
};

/// A snapshot from the clock updater, together with the marker describing how the
/// engine reached it.
///
/// The marker travels WITH the snapshot rather than being read back off the engine.
/// The updater channel buffers up to 100 messages, so a snapshot generated before a
/// sleep catch-up can still be waiting when the catch-up happens; an engine flag read
/// at that moment describes a state that snapshot knows nothing about.
#[derive(Debug, Clone, PartialEq)]
pub struct TickUpdate {
    pub snapshot: GameSnapshot,
    /// Set when this is the tick on which a sleep catch-up re-placed the engine, and
    /// says whether the catch-up changed game. The engine answers that, rather than the
    /// app inferring it from its own previous snapshot — see `CatchUp`.
    pub caught_up: Option<CatchUp>,
}

#[derive(Debug, Clone)]
pub enum Message {
    NewSnapshot(TickUpdate),
    EditTime,
    ChangeTime {
        increase: bool,
        secs: u64,
        timeout: bool,
    },
    TimeEditComplete {
        canceled: bool,
    },
    StartPlayNow,
    EditScores,
    AddNewScore(GameColor),
    ChangeScore {
        color: GameColor,
        increase: bool,
    },
    ScoreEditComplete {
        canceled: bool,
    },
    PenaltyOverview,
    WarningOverview,
    FoulOverview,
    Scroll {
        which: ScrollOption,
        up: bool,
    },
    PenaltyOverviewComplete {
        canceled: bool,
    },
    WarningOverviewComplete {
        canceled: bool,
    },
    FoulOverviewComplete {
        canceled: bool,
    },
    ChangeKind(PenaltyKind),
    ChangeInfraction(Infraction),
    PenaltyEditComplete {
        canceled: bool,
        deleted: bool,
    },
    WarningEditComplete {
        canceled: bool,
        deleted: bool,
        ret_to_overview: bool,
    },
    FoulEditComplete {
        canceled: bool,
        deleted: bool,
        ret_to_overview: bool,
    },
    KeypadPage(KeypadPage),
    KeypadButtonPress(KeypadButton),
    /// A cell in the player-number grid was tapped. Sets the value outright,
    /// unlike `KeypadButtonPress`, which appends a digit. `0` clears the
    /// selection — and on the goal page that means a team goal.
    SelectPlayerNumber(u32),
    ChangeColor(Option<GameColor>),
    AddScoreComplete {
        canceled: bool,
    },
    ShowGameDetails,
    /// Operator tapped the power button on the Settings main page. Opens the
    /// Pi power page (`AppState::PowerPage`).
    OpenPowerPage,
    /// Back on the Pi power page: returns to the Settings page it was opened from,
    /// or the main page if no Settings edit is open.
    ClosePowerPage,
    /// Operator picked one of the three actions on the Pi power page.
    PowerAction(PowerAction),
    /// Spawns a new panel-simulator window (in addition to any already
    /// open). Triggered by the "Open New Display" button on the Display
    /// Options tab. See [`crate::spawn_sim_child`] for the spawn details.
    OpenNewDisplay,
    OpenPortalDetailPage,
    ClosePortalDetailPage,
    /// Emitted when the operator taps BACK on the portal attention
    /// action page. `update()` returns to the portal detail page (the
    /// list the operator came from), not all the way out to the main
    /// application screen.
    ClosePortalAttentionAction,
    PortalEvent(PortalEvent),
    PortalUiTick,
    /// Emitted when the operator taps a queued-item row on the detail
    /// page. `update()` routes stuck items to the attention action page
    /// and young pending items to a forced retry.
    PortalRowTapped(ItemId),
    /// Emitted when the operator taps FORCE THIS GAME RESULT on the
    /// attention action page. `update()` calls
    /// `PortalManager::force_submit` and returns to the detail page.
    PortalForceSubmit(ItemId),
    /// Emitted when the operator taps DISCARD THIS SUBMISSION on the
    /// attention action page. First tap arms the discard; second tap
    /// for the same item confirms and removes it from the queue.
    PortalDiscardTapped(ItemId),
    RequestPortalRefresh,
    /// The operator tapped EVENT while the portal's event list is missing: ask for it now.
    LookForEventList,
    /// Emitted when the operator taps RESTART on the Game info page while a game
    /// is in play. Raises the RESTART GAME confirmation; nothing is reset until the
    /// operator confirms there.
    RequestGameRestart,
    /// Emitted when a portal schedule refresh triggered by
    /// `RequestPortalRefresh` ends without delivering a schedule (e.g. the
    /// site refused it). Clears the Game Info REFRESH button's "Refreshing..."
    /// spinner; the success case is cleared in `RecvSchedule`, and a site that
    /// did not answer, or refused, in `EventFetchFailed`.
    PortalRefreshFinished,
    /// Emitted when the operator taps RETRY ALL on the portal detail
    /// page. `update()` calls `PortalManager::retry_all`, which resets
    /// every queued game (including stuck ones) so the background task
    /// re-attempts them all on its next tick. A plain resend — never a
    /// force-overwrite.
    ///
    /// Not emitted when the portal subsystem failed to start: there is no
    /// background task to retry with, so the button is greyed out (and
    /// `retry_all` refuses as well).
    PortalRetryAll,
    ShowWarnings,
    /// Put line `line` of `list` at the top of its box on the fouls and warnings
    /// summary. It names the line to go to, not a direction: how far a press
    /// moves depends on how many lines fit, which only the box knows.
    ShowSummaryFrom {
        list: SummaryList,
        line: usize,
    },
    EditGameConfig,
    /// Navigate directly to a specific `ConfigPage` inside the Game Options
    /// editor, bypassing the default `ConfigPage::Main` landing. Used by
    /// the game-info table tap-through (Task 7).
    EditGameConfigPage(ConfigPage),
    ChangeConfigPage(ConfigPage),
    ApplyConfigPage(ConfigPage),
    CancelConfigPage(ConfigPage),
    ConfigEditComplete,
    EditParameter(LengthParameter),
    /// Open the LAST 10 SECONDS COUNTDOWN page from App Options. It stages
    /// SHOW COUNTDOWN and AUDIBLE COUNTDOWN, and `ParameterEditComplete` closes
    /// it, like the length editors.
    EditCountdown,
    /// Open the SUDDEN DEATH page from the Game page. It stages whether sudden
    /// death is allowed and its maximum time, and `ParameterEditComplete`
    /// closes it, like the length editors.
    EditSuddenDeath,
    /// SUDDEN DEATH page: NO / YES.
    SetSuddenDeathAllowed(bool),
    /// SUDDEN DEATH page: MAXIMUM TIME NONE (`false`) / SET (`true`).
    SetSuddenDeathMaxSet(bool),
    SelectParameter(ListableParameter),
    ParameterEditComplete {
        canceled: bool,
    },
    ParameterSelected(ListableParameter, String),
    ToggleBoolParameter(BoolGameParameter),
    /// Set where games come from, explicitly rather than by toggling. A toggle
    /// cannot express three states, and naming the target source removes any
    /// question about which one a toggle would land on.
    SelectGameSource(GameSource),
    /// A tap on one of the two source buttons on Game Options. Unlike
    /// `SelectGameSource` — which the MANUAL GAMES button sends, and which only
    /// stages — this one *commits*: it moves the refbox to the other site there
    /// and then. The two controls need separate messages precisely because they
    /// no longer mean the same thing.
    SwitchGameSource(GameSource),
    /// Every keystroke in the custom site's URL field. Stages the text in
    /// `edited_settings` so Cancel discards it like any other pending edit.
    CustomSiteUrlChanged(super::custom_site::TypedSiteUrl),
    CycleParameter(CyclingParameter),
    /// Set how many courts the event runs on (Game Number page). Stages the
    /// value on the keypad page itself, so CANCEL discards it.
    SetCourtCount(u8),
    /// Set the team-timeout count directly (team-timeout edit page 0/1 toggle).
    SetTeamTimeoutCount(u32),
    /// Set the team-timeout length to a preset value (team-timeout edit page).
    SetTeamTimeoutLength(Duration),
    /// Advance the on-screen display mode (Light → Dark → High Contrast → …).
    /// Commits immediately; not part of the DONE/Apply settings round-trip.
    CycleDisplayMode,
    SelectLanguage(Language),
    LanguageSelectComplete {
        canceled: bool,
    },
    /// Operator tapped a sound in the buzzer picker (stages the selection).
    SelectBuzzer(BuzzerSound),
    /// Operator pressed TEST in the buzzer picker — plays the staged sound.
    TestBuzzer,
    RequestRemoteId,
    // Constructed by the Sound-page button on non-Linux only; on Linux the Pi
    // has a fixed dedicated speaker so the button is compiled out. The variant
    // is kept ungated so the worker match and update() arm stay uniform.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    UpdateAudioOutput,
    GotRemoteId(RemoteId),
    DeleteRemote(usize),
    ConfirmationSelected(ConfirmationOption),
    TeamTimeout(GameColor, bool),
    RefTimeout(bool),
    PenaltyShot(bool),
    EndTimeout,
    CancelTimeout,
    ConfirmScores(TickUpdate),
    /// The green button on the score-confirmation page. `tie` is what the button read when it
    /// was tapped, so a tap is not taken for a result the operator did not see.
    ConfirmFinalScore {
        tie: bool,
    },
    /// ADD NEW GOAL on the score-confirmation page.
    AddGoalInConfirm,
    AutoConfirmScores(TickUpdate),
    RecvEventList(Vec<Event>),
    /// The portal's event list could not be fetched. Starts the wait before it
    /// is asked for again.
    EventListFailed {
        unreachable: bool,
    },
    /// An event's schedule or teams could not be fetched. `unreachable` when the site did
    /// not answer, which starts the wait before that piece is asked for again; a site that
    /// answered with an error is not asked again. Carries the site generation it was issued
    /// under, so a failure from a site the refbox has left is dropped.
    EventFetchFailed {
        event: EventId,
        fetch: EventFetch,
        unreachable: bool,
        issued_at: u64,
    },
    /// The teams entered in an event. Carries the site generation it was
    /// fetched under so a reply from a site the refbox has left cannot be
    /// filed against the site it is on now.
    RecvTeamsList(EventId, TeamList, u64),
    /// A team's roster arrived from the site in use, reduced to the cap numbers
    /// on it. Players with no cap number are dropped at the fetch — there is
    /// nothing to tap for them.
    ///
    /// Tagged with the site generation the request went out under. The tag is
    /// what lets the handler drop a reply that lands after a source switch: the
    /// roster cache is keyed by team id alone, and a team id is whatever text
    /// the serving site chose to send. This used to be a `GameSource`, which
    /// could not tell one custom site from another — the generation can.
    RecvTeamRoster(TeamId, Vec<u8>, u64),
    /// An event's schedule. Carries the site generation it was fetched under so
    /// a reply from a site the refbox has left cannot fill the court and game
    /// pickers of the site it is on now.
    RecvSchedule(EventId, Schedule, u64),
    /// A site's answer to a login attempt. Carries the site generation the
    /// login was issued under, because this reply is a *credential*: a key from
    /// the site the refbox has left must never be installed on the client it is
    /// pointing at now, nor saved into that site's slot in the config. Also
    /// carries the `EventId` the login was issued for, captured at the moment
    /// the request went out -- the key is only ever valid for that event, so
    /// filing it under whatever event happens to be selected when the answer
    /// lands would risk filing it under one that never issued it.
    RecvPortalToken(PortalTokenResponse, EventId, u64),
    /// A login for this event ended without an answer the refbox can use: the site
    /// could not be reached, or answered with an error. Carries the site generation
    /// it was issued under.
    PortalLoginFailed(EventId, u64),
    /// Result of a token check for a specific event. Carries the `EventId` it was
    /// checked for, so a late reply for a previously selected event can be dropped,
    /// and the number of the check, so a reply overtaken by a newer check, a login or
    /// a change of site is dropped too.
    RecvTokenStatus(EventId, TokenStatus, u64),
    StopClock,
    StartClock,
    /// Operator pressed Start in BeepTest mode.
    BeepTestStart,
    /// Operator pressed Stop in BeepTest mode.
    BeepTestStop,
    /// Operator pressed Reset in BeepTest mode.
    BeepTestReset,
    /// Tick from the timer subscription; advances the cadence engine.
    BeepTestTick,
    /// Operator pressed Settings on the BeepTest main view. Opens the
    /// BeepTest-specific Settings landing page.
    BeepTestOpenSettings,
    /// Operator pressed Back/Done on the BeepTest Settings landing.
    /// Returns to the BeepTest main view.
    BeepTestCloseSettings,
    /// Operator pressed Language on the BeepTest Settings landing. Seeds
    /// `edited_settings.pending_language` / `original_language` with the
    /// current language and navigates to the BeepTest-specific Language
    /// picker sub-page (no timeout ribbon, BeepTest layout).
    BeepTestEditOpenLanguage,
    /// Operator pressed Cancel on the BeepTest Language picker. Discards
    /// the staged language and returns to the BeepTest Settings landing.
    BeepTestLanguageCancel,
    /// Operator pressed Done/Restart on the BeepTest Language picker.
    /// Commits the staged language to disk; if the font family changed,
    /// the app restarts (mirroring `LanguageSelectComplete`'s restart
    /// branch). Otherwise applies the new language to the running UI and
    /// returns to the BeepTest Settings landing.
    BeepTestLanguageApply,
    /// Operator pressed Sound Settings on the BeepTest Settings landing.
    /// Seeds `edited_settings` with a clone of the current sound settings
    /// so the existing `ToggleBoolParameter` / `CycleParameter` handlers
    /// (which mutate `edited_settings`) can be reused, then navigates to
    /// the BeepTest Sound Settings sub-page.
    BeepTestEditOpenSound,
    /// Operator pressed Save on the BeepTest Sound Settings sub-page.
    /// Commits the staged sound edits to live config, persists to disk,
    /// and returns to the BeepTest Settings landing.
    BeepTestSoundSettingsSave,
    /// Operator pressed Cancel on the BeepTest Sound Settings sub-page.
    /// Discards staged sound edits and returns to the BeepTest Settings
    /// landing.
    BeepTestSoundSettingsCancel,
    /// Operator pressed Edit Levels on the BeepTest Settings landing.
    /// Seeds `edited_settings.beep_test_levels` with a clone of the
    /// current level list and `edited_settings.selected_level = 0`,
    /// then navigates to the Edit Levels sub-page.
    BeepTestEditOpenLevels,
    /// Operator tapped a column header or cell on the Edit Levels page.
    /// Sets `edited_settings.selected_level` to the tapped column's
    /// 0-based index.
    BeepTestEditSelectLevel(usize),
    /// Operator pressed `[+]` next to Count on the Edit Levels page.
    BeepTestEditCountInc,
    /// Operator pressed `[-]` next to Count on the Edit Levels page.
    BeepTestEditCountDec,
    /// Operator pressed `[+]` next to Time on the Edit Levels page.
    BeepTestEditDurationInc,
    /// Operator pressed `[-]` next to Time on the Edit Levels page.
    BeepTestEditDurationDec,
    /// Operator pressed `[+NEW]` on the Edit Levels page; appends a new
    /// level with default values and selects it.
    BeepTestEditAddLevel,
    /// Operator pressed `[REMOVE LEVEL]` on the Edit Levels page; removes
    /// the currently-selected level. No-op when only one level remains.
    BeepTestEditRemoveLevel,
    /// Operator tapped a court-length preset on the BeepTest Edit Levels
    /// sub-page. Replaces the staged levels with that preset's schedule; the
    /// page's existing Apply footer commits it.
    BeepTestEditSelectPreset(BeepTestPreset),
    /// Operator pressed Save on the Edit Levels page. Commits the staged
    /// level list to live config, persists to disk, and returns to the
    /// BeepTest Settings landing.
    BeepTestEditLevelsSave,
    /// Operator pressed Cancel on the Edit Levels page. Discards staged
    /// level edits and returns to the BeepTest Settings landing.
    BeepTestEditLevelsCancel,
    /// Operator pressed the buzzer-sound tile on the BeepTest Sound Settings
    /// sub-page. Navigates to the full-page BeepTest Buzzer picker
    /// (`BeepTestConfigPage::Buzzer`). `edited_settings` is already seeded
    /// by `BeepTestEditOpenSound`; this handler does NOT re-seed it.
    BeepTestEditOpenBuzzer,
    /// Operator tapped a buzzer-sound cell on the BeepTest Buzzer picker.
    /// Stages the selected sound into `edited_settings.sound.buzzer_sound`.
    BeepTestSelectBuzzer(BuzzerSound),
    /// Operator pressed TEST on the BeepTest Buzzer picker. Plays the
    /// currently-staged buzzer sound without committing it.
    BeepTestTestBuzzer,
    /// Operator pressed Apply on the BeepTest Buzzer picker. Returns to the
    /// BeepTest Sound Settings sub-page with the staged sound kept; the
    /// existing `BeepTestSoundSettingsSave` path persists it.
    BeepTestBuzzerSave,
    /// Operator pressed Cancel on the BeepTest Buzzer picker. Reverts
    /// `edited_settings.sound.buzzer_sound` to the live value and returns
    /// to the BeepTest Sound Settings sub-page.
    BeepTestBuzzerCancel,
    /// Operator pressed RESTART TO APPLY on the BeepTest Settings landing
    /// after cycling the App Mode. Commits the staged mode. When the mode
    /// differs from the current mode, the app restarts (mirroring the
    /// existing mode-change exe-restart flow used by the hockey-mode
    /// PortalTenantSwitch confirmation).
    BeepTestRestartToApply,
    /// Cycle the in-memory BeepTest display layout (session-only, live-apply).
    BeepTestCycleDisplayLayout,
    AlarmPressed,
    AlarmReleased,
    SpacebarPressed,
    SpacebarReleased,
    AlarmDelayElapsed(u64),
    /// Press-down on a used-up (greyed) team timeout button — begins the
    /// 3-second hold-to-revive.
    TimeoutRevivePressed(GameColor),
    /// Release of a hold-to-revive press before it completed.
    TimeoutReviveReleased(GameColor),
    /// The 3-second revive hold elapsed for the given team (token guards stale timers).
    TimeoutReviveHoldElapsed(u64, GameColor),
    TimeUpdaterStarted(Sender<SharedGame>),
    OpenUpdatesPage,
    UpdatesCheck,
    UpdatesConfirmInstall,
    UpdatesRevert,
    UpdatesConfirmRevert,
    UpdatesCheckDone(Result<crate::updater::release::ReleaseInfo, UpdateUiError>),
    UpdatesDownloaded(Result<String, UpdateUiError>),
    UpdatesVerified(Result<(), UpdateUiError>),
    UpdatesInstalled(Result<(), UpdateUiError>),
    UpdatesBack,
    /// Fired roughly 20 seconds after startup. Receiving it proves the app
    /// launched healthily, so the update trial marker is cleared (the safety
    /// net no longer needs to auto-revert on the next boot).
    UpdaterHealthyCheck,
    NoAction,
    /// A tap tagged with the kind of screen it was drawn on. `update()` takes the
    /// tag off with `untag` before `handle_message` sees the message, dropping a
    /// tap that arrives after its screen has gone.
    Tap {
        screen: ScreenKind,
        message: Box<Message>,
    },
}

impl Message {
    /// Whether this message may be dropped when it arrives after the screen it was
    /// drawn on has gone. `false` for the release halves of the press-and-hold
    /// buttons (losing one would leave the buzzer on or a hold running) and for
    /// every message that does not come from the screen; `true` for every other
    /// tap. Exhaustive with no `_` arm, so a new message does not compile until it
    /// is classified.
    pub fn may_drop_when_late(&self) -> bool {
        match self {
            Self::Tap { message, .. } => message.may_drop_when_late(),

            // Release halves of the press-and-hold buttons.
            Self::AlarmReleased | Self::TimeoutReviveReleased(_) => false,

            // Not from the screen: clock ticks, portal and updater replies,
            // timers, the keyboard, and the app's own follow-ups.
            Self::NewSnapshot(_)
            | Self::ConfirmScores(_)
            | Self::AutoConfirmScores(_)
            | Self::PortalEvent(_)
            | Self::PortalUiTick
            | Self::PortalRefreshFinished
            | Self::RecvEventList(_)
            | Self::EventListFailed { .. }
            | Self::EventFetchFailed { .. }
            | Self::RecvTeamsList(_, _, _)
            | Self::RecvTeamRoster(_, _, _)
            | Self::RecvSchedule(_, _, _)
            | Self::RecvPortalToken(_, _, _)
            | Self::PortalLoginFailed(_, _)
            | Self::RecvTokenStatus(_, _, _)
            | Self::GotRemoteId(_)
            | Self::BeepTestTick
            | Self::SpacebarPressed
            | Self::SpacebarReleased
            | Self::AlarmDelayElapsed(_)
            | Self::TimeoutReviveHoldElapsed(_, _)
            | Self::TimeUpdaterStarted(_)
            | Self::UpdatesCheckDone(_)
            | Self::UpdatesDownloaded(_)
            | Self::UpdatesVerified(_)
            | Self::UpdatesInstalled(_)
            | Self::UpdaterHealthyCheck
            | Self::NoAction => false,

            // On-screen taps, the press halves of the hold buttons included.
            Self::EditTime
            | Self::ChangeTime { .. }
            | Self::TimeEditComplete { .. }
            | Self::StartPlayNow
            | Self::EditScores
            | Self::AddNewScore(_)
            | Self::ChangeScore { .. }
            | Self::ScoreEditComplete { .. }
            | Self::PenaltyOverview
            | Self::WarningOverview
            | Self::FoulOverview
            | Self::Scroll { .. }
            | Self::ShowSummaryFrom { .. }
            | Self::PenaltyOverviewComplete { .. }
            | Self::WarningOverviewComplete { .. }
            | Self::FoulOverviewComplete { .. }
            | Self::ChangeKind(_)
            | Self::ChangeInfraction(_)
            | Self::PenaltyEditComplete { .. }
            | Self::WarningEditComplete { .. }
            | Self::FoulEditComplete { .. }
            | Self::KeypadPage(_)
            | Self::KeypadButtonPress(_)
            | Self::SelectPlayerNumber(_)
            | Self::ChangeColor(_)
            | Self::AddScoreComplete { .. }
            | Self::ShowGameDetails
            | Self::OpenPowerPage
            | Self::ClosePowerPage
            | Self::PowerAction(_)
            | Self::OpenNewDisplay
            | Self::OpenPortalDetailPage
            | Self::ClosePortalDetailPage
            | Self::ClosePortalAttentionAction
            | Self::PortalRowTapped(_)
            | Self::PortalForceSubmit(_)
            | Self::PortalDiscardTapped(_)
            | Self::RequestPortalRefresh
            | Self::LookForEventList
            | Self::RequestGameRestart
            | Self::PortalRetryAll
            | Self::ShowWarnings
            | Self::EditGameConfig
            | Self::EditGameConfigPage(_)
            | Self::ChangeConfigPage(_)
            | Self::ApplyConfigPage(_)
            | Self::CancelConfigPage(_)
            | Self::ConfigEditComplete
            | Self::EditParameter(_)
            | Self::EditCountdown
            | Self::EditSuddenDeath
            | Self::SetSuddenDeathAllowed(_)
            | Self::SetSuddenDeathMaxSet(_)
            | Self::SelectParameter(_)
            | Self::ParameterEditComplete { .. }
            | Self::ParameterSelected(_, _)
            | Self::ToggleBoolParameter(_)
            | Self::SelectGameSource(_)
            | Self::SwitchGameSource(_)
            | Self::CustomSiteUrlChanged(_)
            | Self::CycleParameter(_)
            | Self::SetCourtCount(_)
            | Self::SetTeamTimeoutCount(_)
            | Self::SetTeamTimeoutLength(_)
            | Self::CycleDisplayMode
            | Self::SelectLanguage(_)
            | Self::LanguageSelectComplete { .. }
            | Self::SelectBuzzer(_)
            | Self::TestBuzzer
            | Self::RequestRemoteId
            | Self::UpdateAudioOutput
            | Self::DeleteRemote(_)
            | Self::ConfirmationSelected(_)
            | Self::TeamTimeout(_, _)
            | Self::RefTimeout(_)
            | Self::PenaltyShot(_)
            | Self::EndTimeout
            | Self::CancelTimeout
            | Self::ConfirmFinalScore { .. }
            | Self::AddGoalInConfirm
            | Self::StopClock
            | Self::StartClock
            | Self::BeepTestStart
            | Self::BeepTestStop
            | Self::BeepTestReset
            | Self::BeepTestOpenSettings
            | Self::BeepTestCloseSettings
            | Self::BeepTestEditOpenLanguage
            | Self::BeepTestLanguageCancel
            | Self::BeepTestLanguageApply
            | Self::BeepTestEditOpenSound
            | Self::BeepTestSoundSettingsSave
            | Self::BeepTestSoundSettingsCancel
            | Self::BeepTestEditOpenLevels
            | Self::BeepTestEditSelectLevel(_)
            | Self::BeepTestEditCountInc
            | Self::BeepTestEditCountDec
            | Self::BeepTestEditDurationInc
            | Self::BeepTestEditDurationDec
            | Self::BeepTestEditAddLevel
            | Self::BeepTestEditRemoveLevel
            | Self::BeepTestEditSelectPreset(_)
            | Self::BeepTestEditLevelsSave
            | Self::BeepTestEditLevelsCancel
            | Self::BeepTestEditOpenBuzzer
            | Self::BeepTestSelectBuzzer(_)
            | Self::BeepTestTestBuzzer
            | Self::BeepTestBuzzerSave
            | Self::BeepTestBuzzerCancel
            | Self::BeepTestRestartToApply
            | Self::BeepTestCycleDisplayLayout
            | Self::AlarmPressed
            | Self::TimeoutRevivePressed(_)
            | Self::OpenUpdatesPage
            | Self::UpdatesCheck
            | Self::UpdatesConfirmInstall
            | Self::UpdatesRevert
            | Self::UpdatesConfirmRevert
            | Self::UpdatesBack => true,
        }
    }

    pub fn is_repeatable(&self) -> bool {
        match self {
            Self::Tap { message, .. } => message.is_repeatable(),

            Self::NewSnapshot(_)
            | Self::ChangeTime { .. }
            | Self::ChangeScore { .. }
            | Self::Scroll { .. }
            | Self::ShowSummaryFrom { .. }
            | Self::KeypadButtonPress(_)
            | Self::SelectPlayerNumber(_)
            | Self::ToggleBoolParameter(_)
            | Self::SelectGameSource(_)
            | Self::SwitchGameSource(_)
            | Self::CustomSiteUrlChanged(_)
            | Self::CycleParameter(_)
            | Self::RecvEventList(_)
            | Self::EventListFailed { .. }
            | Self::EventFetchFailed { .. }
            | Self::RecvTeamsList(_, _, _)
            | Self::RecvTeamRoster(_, _, _)
            | Self::RecvSchedule(_, _, _)
            | Self::RecvPortalToken(_, _, _)
            | Self::PortalLoginFailed(_, _)
            | Self::RecvTokenStatus(_, _, _)
            | Self::TimeUpdaterStarted(_)
            | Self::PortalEvent(_)
            | Self::PortalUiTick
            | Self::PortalRefreshFinished
            | Self::BeepTestTick
            | Self::NoAction
            | Self::OpenNewDisplay => true,

            Self::EditTime
            | Self::TimeEditComplete { .. }
            | Self::StartPlayNow
            | Self::EditScores
            | Self::AddNewScore(_)
            | Self::ScoreEditComplete { .. }
            | Self::PenaltyOverview
            | Self::WarningOverview
            | Self::FoulOverview
            | Self::PenaltyOverviewComplete { .. }
            | Self::WarningOverviewComplete { .. }
            | Self::FoulOverviewComplete { .. }
            | Self::ChangeKind(_)
            | Self::ChangeInfraction(_)
            | Self::PenaltyEditComplete { .. }
            | Self::WarningEditComplete { .. }
            | Self::FoulEditComplete { .. }
            | Self::KeypadPage(_)
            | Self::ChangeColor(_)
            | Self::AddScoreComplete { .. }
            | Self::ShowGameDetails
            | Self::OpenPortalDetailPage
            | Self::ClosePortalDetailPage
            | Self::ClosePortalAttentionAction
            | Self::PortalRowTapped(_)
            | Self::PortalForceSubmit(_)
            | Self::PortalDiscardTapped(_)
            | Self::RequestPortalRefresh
            | Self::LookForEventList
            | Self::RequestGameRestart
            | Self::PortalRetryAll
            | Self::ShowWarnings
            | Self::EditGameConfig
            | Self::EditGameConfigPage(_)
            | Self::ChangeConfigPage(_)
            | Self::ApplyConfigPage(_)
            | Self::CancelConfigPage(_)
            | Self::ConfigEditComplete
            | Self::EditParameter(_)
            | Self::EditCountdown
            | Self::EditSuddenDeath
            | Self::SetSuddenDeathAllowed(_)
            | Self::SetSuddenDeathMaxSet(_)
            | Self::SelectParameter(_)
            | Self::ParameterEditComplete { .. }
            | Self::ParameterSelected(_, _)
            | Self::CycleDisplayMode
            | Self::SelectLanguage(_)
            | Self::LanguageSelectComplete { .. }
            | Self::SelectBuzzer(_)
            | Self::TestBuzzer
            | Self::RequestRemoteId
            | Self::UpdateAudioOutput
            | Self::GotRemoteId(_)
            | Self::DeleteRemote(_)
            | Self::ConfirmationSelected(_)
            | Self::TeamTimeout(_, _)
            | Self::RefTimeout(_)
            | Self::PenaltyShot(_)
            | Self::EndTimeout
            | Self::CancelTimeout
            | Self::ConfirmScores(_)
            | Self::ConfirmFinalScore { .. }
            | Self::AddGoalInConfirm
            | Self::AutoConfirmScores(_)
            | Self::StopClock
            | Self::StartClock
            | Self::BeepTestStart
            | Self::BeepTestStop
            | Self::BeepTestReset
            | Self::BeepTestOpenSettings
            | Self::BeepTestCloseSettings
            | Self::BeepTestEditOpenLanguage
            | Self::BeepTestLanguageCancel
            | Self::BeepTestLanguageApply
            | Self::BeepTestEditOpenSound
            | Self::BeepTestSoundSettingsSave
            | Self::BeepTestSoundSettingsCancel
            | Self::BeepTestEditOpenLevels
            | Self::BeepTestEditSelectLevel(_)
            | Self::BeepTestEditCountInc
            | Self::BeepTestEditCountDec
            | Self::BeepTestEditDurationInc
            | Self::BeepTestEditDurationDec
            | Self::BeepTestEditAddLevel
            | Self::BeepTestEditRemoveLevel
            | Self::BeepTestEditSelectPreset(_)
            | Self::BeepTestEditLevelsSave
            | Self::BeepTestEditLevelsCancel
            | Self::BeepTestEditOpenBuzzer
            | Self::BeepTestSelectBuzzer(_)
            | Self::BeepTestTestBuzzer
            | Self::BeepTestBuzzerSave
            | Self::BeepTestBuzzerCancel
            | Self::BeepTestRestartToApply
            | Self::BeepTestCycleDisplayLayout
            | Self::AlarmPressed
            | Self::AlarmReleased
            | Self::SpacebarPressed
            | Self::SpacebarReleased
            | Self::AlarmDelayElapsed(_)
            | Self::TimeoutRevivePressed(_)
            | Self::TimeoutReviveReleased(_)
            | Self::TimeoutReviveHoldElapsed(_, _)
            | Self::OpenUpdatesPage
            | Self::UpdatesCheck
            | Self::UpdatesConfirmInstall
            | Self::UpdatesRevert
            | Self::UpdatesConfirmRevert
            | Self::UpdatesCheckDone(_)
            | Self::UpdatesDownloaded(_)
            | Self::UpdatesVerified(_)
            | Self::UpdatesInstalled(_)
            | Self::UpdatesBack
            | Self::UpdaterHealthyCheck
            | Self::SetCourtCount(_)
            | Self::SetTeamTimeoutCount(_)
            | Self::SetTeamTimeoutLength(_)
            | Self::OpenPowerPage
            | Self::ClosePowerPage
            | Self::PowerAction(_) => false,
        }
    }
}

impl PartialEq for Message {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::EditTime, Self::EditTime)
            | (Self::StartPlayNow, Self::StartPlayNow)
            | (Self::EditScores, Self::EditScores)
            | (Self::PenaltyOverview, Self::PenaltyOverview)
            | (Self::WarningOverview, Self::WarningOverview)
            | (Self::FoulOverview, Self::FoulOverview)
            | (Self::ShowGameDetails, Self::ShowGameDetails)
            | (Self::OpenPowerPage, Self::OpenPowerPage)
            | (Self::ClosePowerPage, Self::ClosePowerPage)
            | (Self::OpenNewDisplay, Self::OpenNewDisplay)
            | (Self::OpenPortalDetailPage, Self::OpenPortalDetailPage)
            | (Self::ClosePortalDetailPage, Self::ClosePortalDetailPage)
            | (Self::ClosePortalAttentionAction, Self::ClosePortalAttentionAction)
            | (Self::PortalUiTick, Self::PortalUiTick)
            | (Self::RequestPortalRefresh, Self::RequestPortalRefresh)
            | (Self::LookForEventList, Self::LookForEventList)
            | (Self::RequestGameRestart, Self::RequestGameRestart)
            | (Self::PortalRefreshFinished, Self::PortalRefreshFinished)
            | (Self::PortalRetryAll, Self::PortalRetryAll)
            | (Self::ShowWarnings, Self::ShowWarnings)
            | (Self::EditCountdown, Self::EditCountdown)
            | (Self::EditSuddenDeath, Self::EditSuddenDeath)
            | (Self::EditGameConfig, Self::EditGameConfig)
            | (Self::ConfigEditComplete, Self::ConfigEditComplete)
            | (Self::RequestRemoteId, Self::RequestRemoteId)
            | (Self::UpdateAudioOutput, Self::UpdateAudioOutput)
            | (Self::EndTimeout, Self::EndTimeout)
            | (Self::AddGoalInConfirm, Self::AddGoalInConfirm)
            | (Self::CancelTimeout, Self::CancelTimeout)
            | (Self::StopClock, Self::StopClock)
            | (Self::StartClock, Self::StartClock)
            | (Self::BeepTestStart, Self::BeepTestStart)
            | (Self::BeepTestStop, Self::BeepTestStop)
            | (Self::BeepTestReset, Self::BeepTestReset)
            | (Self::BeepTestTick, Self::BeepTestTick)
            | (Self::BeepTestOpenSettings, Self::BeepTestOpenSettings)
            | (Self::BeepTestCloseSettings, Self::BeepTestCloseSettings)
            | (Self::BeepTestEditOpenLanguage, Self::BeepTestEditOpenLanguage)
            | (Self::BeepTestLanguageCancel, Self::BeepTestLanguageCancel)
            | (Self::BeepTestLanguageApply, Self::BeepTestLanguageApply)
            | (Self::BeepTestEditOpenSound, Self::BeepTestEditOpenSound)
            | (Self::BeepTestSoundSettingsSave, Self::BeepTestSoundSettingsSave)
            | (Self::BeepTestSoundSettingsCancel, Self::BeepTestSoundSettingsCancel)
            | (Self::BeepTestEditOpenLevels, Self::BeepTestEditOpenLevels)
            | (Self::BeepTestEditCountInc, Self::BeepTestEditCountInc)
            | (Self::BeepTestEditCountDec, Self::BeepTestEditCountDec)
            | (Self::BeepTestEditDurationInc, Self::BeepTestEditDurationInc)
            | (Self::BeepTestEditDurationDec, Self::BeepTestEditDurationDec)
            | (Self::BeepTestEditAddLevel, Self::BeepTestEditAddLevel)
            | (Self::BeepTestEditRemoveLevel, Self::BeepTestEditRemoveLevel)
            | (Self::BeepTestEditLevelsSave, Self::BeepTestEditLevelsSave)
            | (Self::BeepTestEditLevelsCancel, Self::BeepTestEditLevelsCancel)
            | (Self::BeepTestRestartToApply, Self::BeepTestRestartToApply)
            | (Self::BeepTestCycleDisplayLayout, Self::BeepTestCycleDisplayLayout)
            | (Self::CycleDisplayMode, Self::CycleDisplayMode)
            | (Self::AlarmPressed, Self::AlarmPressed)
            | (Self::AlarmReleased, Self::AlarmReleased)
            | (Self::SpacebarPressed, Self::SpacebarPressed)
            | (Self::SpacebarReleased, Self::SpacebarReleased)
            | (Self::OpenUpdatesPage, Self::OpenUpdatesPage)
            | (Self::UpdatesCheck, Self::UpdatesCheck)
            | (Self::UpdatesConfirmInstall, Self::UpdatesConfirmInstall)
            | (Self::UpdatesRevert, Self::UpdatesRevert)
            | (Self::UpdatesConfirmRevert, Self::UpdatesConfirmRevert)
            | (Self::UpdatesBack, Self::UpdatesBack)
            | (Self::UpdaterHealthyCheck, Self::UpdaterHealthyCheck)
            | (Self::NoAction, Self::NoAction) => true,
            (Self::AlarmDelayElapsed(a), Self::AlarmDelayElapsed(b)) => a == b,
            (Self::TimeoutRevivePressed(a), Self::TimeoutRevivePressed(b)) => a == b,
            (Self::TimeoutReviveReleased(a), Self::TimeoutReviveReleased(b)) => a == b,
            (Self::TimeoutReviveHoldElapsed(a, b), Self::TimeoutReviveHoldElapsed(c, d)) => {
                a == c && b == d
            }

            (Self::NewSnapshot(a), Self::NewSnapshot(b)) => a == b,
            (
                Self::ChangeTime {
                    increase: a,
                    secs: b,
                    timeout: c,
                },
                Self::ChangeTime {
                    increase: d,
                    secs: e,
                    timeout: f,
                },
            ) => a == d && b == e && c == f,
            (Self::TimeEditComplete { canceled: a }, Self::TimeEditComplete { canceled: b }) => {
                a == b
            }
            (
                Self::ChangeScore {
                    color: a,
                    increase: b,
                },
                Self::ChangeScore {
                    color: c,
                    increase: d,
                },
            ) => a == c && b == d,
            (Self::ScoreEditComplete { canceled: a }, Self::ScoreEditComplete { canceled: b }) => {
                a == b
            }
            (Self::Scroll { which: a, up: b }, Self::Scroll { which: c, up: d }) => {
                a == c && b == d
            }
            (
                Self::ShowSummaryFrom { list: a, line: b },
                Self::ShowSummaryFrom { list: c, line: d },
            ) => a == c && b == d,
            (
                Self::PenaltyOverviewComplete { canceled: a },
                Self::PenaltyOverviewComplete { canceled: b },
            ) => a == b,
            (
                Self::WarningOverviewComplete { canceled: a },
                Self::WarningOverviewComplete { canceled: b },
            ) => a == b,
            (
                Self::FoulOverviewComplete { canceled: a },
                Self::FoulOverviewComplete { canceled: b },
            ) => a == b,
            (Self::ChangeKind(a), Self::ChangeKind(b)) => a == b,
            (Self::ChangeInfraction(a), Self::ChangeInfraction(b)) => a == b,
            (
                Self::PenaltyEditComplete {
                    canceled: a,
                    deleted: b,
                },
                Self::PenaltyEditComplete {
                    canceled: c,
                    deleted: d,
                },
            ) => a == c && b == d,
            (
                Self::WarningEditComplete {
                    canceled: a,
                    deleted: b,
                    ret_to_overview: c,
                },
                Self::WarningEditComplete {
                    canceled: d,
                    deleted: e,
                    ret_to_overview: f,
                },
            ) => a == d && b == e && c == f,
            (
                Self::FoulEditComplete {
                    canceled: a,
                    deleted: b,
                    ret_to_overview: c,
                },
                Self::FoulEditComplete {
                    canceled: d,
                    deleted: e,
                    ret_to_overview: f,
                },
            ) => a == d && b == e && c == f,
            (Self::KeypadPage(a), Self::KeypadPage(b)) => a == b,
            (Self::KeypadButtonPress(a), Self::KeypadButtonPress(b)) => a == b,
            (Self::SelectPlayerNumber(a), Self::SelectPlayerNumber(b)) => a == b,
            (Self::ChangeColor(a), Self::ChangeColor(b)) => a == b,
            (Self::AddScoreComplete { canceled: a }, Self::AddScoreComplete { canceled: b }) => {
                a == b
            }
            (Self::ConfirmScores(a), Self::ConfirmScores(b)) => a == b,
            (Self::ConfirmFinalScore { tie: a }, Self::ConfirmFinalScore { tie: b }) => a == b,
            (Self::AutoConfirmScores(a), Self::AutoConfirmScores(b)) => a == b,
            (Self::EditParameter(a), Self::EditParameter(b)) => a == b,
            (Self::SelectParameter(a), Self::SelectParameter(b)) => a == b,
            (
                Self::ParameterEditComplete { canceled: a },
                Self::ParameterEditComplete { canceled: b },
            ) => a == b,
            (Self::ParameterSelected(a, b), Self::ParameterSelected(c, d)) => a == c && b == d,
            (Self::ToggleBoolParameter(a), Self::ToggleBoolParameter(b)) => a == b,
            (Self::SelectGameSource(a), Self::SelectGameSource(b)) => a == b,
            (Self::SwitchGameSource(a), Self::SwitchGameSource(b)) => a == b,
            (Self::CustomSiteUrlChanged(a), Self::CustomSiteUrlChanged(b)) => a == b,
            (Self::CycleParameter(a), Self::CycleParameter(b)) => a == b,
            (Self::EditGameConfigPage(a), Self::EditGameConfigPage(b)) => a == b,
            (Self::ApplyConfigPage(a), Self::ApplyConfigPage(b)) => a == b,
            (Self::CancelConfigPage(a), Self::CancelConfigPage(b)) => a == b,
            (Self::SelectLanguage(a), Self::SelectLanguage(b)) => a == b,
            (
                Self::LanguageSelectComplete { canceled: a },
                Self::LanguageSelectComplete { canceled: b },
            ) => a == b,
            (Self::SelectBuzzer(a), Self::SelectBuzzer(b)) => a == b,
            (Self::BeepTestSelectBuzzer(a), Self::BeepTestSelectBuzzer(b)) => a == b,
            (Self::GotRemoteId(a), Self::GotRemoteId(b)) => a == b,
            (Self::DeleteRemote(a), Self::DeleteRemote(b)) => a == b,
            (Self::PortalRowTapped(a), Self::PortalRowTapped(b)) => a == b,
            (Self::PortalForceSubmit(a), Self::PortalForceSubmit(b)) => a == b,
            (Self::PortalDiscardTapped(a), Self::PortalDiscardTapped(b)) => a == b,
            // `PortalEvent` is an incoming stream payload that is never
            // used for message deduplication; treat two PortalEvents as
            // unequal so every event is delivered to `update()`.
            (Self::PortalEvent(_), Self::PortalEvent(_)) => false,
            (Self::ConfirmationSelected(a), Self::ConfirmationSelected(b)) => a == b,
            (Self::PowerAction(a), Self::PowerAction(b)) => a == b,
            (Self::BeepTestEditSelectLevel(a), Self::BeepTestEditSelectLevel(b)) => a == b,
            (Self::BeepTestEditSelectPreset(a), Self::BeepTestEditSelectPreset(b)) => a == b,
            (Self::TeamTimeout(a, b), Self::TeamTimeout(c, d)) => a == c && b == d,
            (Self::RefTimeout(a), Self::RefTimeout(b)) => a == b,
            (Self::PenaltyShot(a), Self::PenaltyShot(b)) => a == b,
            (Self::TimeUpdaterStarted(a), Self::TimeUpdaterStarted(b)) => a.same_channel(b),
            (Self::RecvEventList(a), Self::RecvEventList(b)) => a == b,
            (
                Self::EventFetchFailed {
                    event: a,
                    fetch: b,
                    unreachable: c,
                    issued_at: d,
                },
                Self::EventFetchFailed {
                    event: e,
                    fetch: f,
                    unreachable: g,
                    issued_at: h,
                },
            ) => a == e && b == f && c == g && d == h,
            (Self::RecvTeamsList(a, b, c), Self::RecvTeamsList(d, e, f)) => {
                a == d && b == e && c == f
            }
            (Self::RecvTeamRoster(a, b, c), Self::RecvTeamRoster(d, e, f)) => {
                a == d && b == e && c == f
            }
            (Self::RecvSchedule(a, b, c), Self::RecvSchedule(d, e, f)) => {
                a == d && b == e && c == f
            }
            (Self::RecvPortalToken(a, b, c), Self::RecvPortalToken(d, e, f)) => {
                a == d && b == e && c == f
            }
            (Self::PortalLoginFailed(a, b), Self::PortalLoginFailed(c, d)) => a == c && b == d,
            (
                Self::EventListFailed { unreachable: a },
                Self::EventListFailed { unreachable: b },
            ) => a == b,
            (Self::RecvTokenStatus(a, b, c), Self::RecvTokenStatus(d, e, f)) => {
                a == d && b == e && c == f
            }
            (Self::SetCourtCount(a), Self::SetCourtCount(b)) => a == b,
            (Self::SetTeamTimeoutCount(a), Self::SetTeamTimeoutCount(b)) => a == b,
            (Self::SetTeamTimeoutLength(a), Self::SetTeamTimeoutLength(b)) => a == b,
            (Self::SetSuddenDeathAllowed(a), Self::SetSuddenDeathAllowed(b)) => a == b,
            (Self::SetSuddenDeathMaxSet(a), Self::SetSuddenDeathMaxSet(b)) => a == b,
            (Self::UpdatesCheckDone(a), Self::UpdatesCheckDone(b)) => a == b,
            (Self::UpdatesDownloaded(a), Self::UpdatesDownloaded(b)) => a == b,
            (Self::UpdatesVerified(a), Self::UpdatesVerified(b)) => a == b,
            (Self::UpdatesInstalled(a), Self::UpdatesInstalled(b)) => a == b,
            (
                Self::Tap {
                    screen: a,
                    message: b,
                },
                Self::Tap {
                    screen: c,
                    message: d,
                },
            ) => a == c && b == d,

            (Self::NewSnapshot(_), _)
            | (Self::EditTime, _)
            | (Self::ChangeTime { .. }, _)
            | (Self::TimeEditComplete { .. }, _)
            | (Self::StartPlayNow, _)
            | (Self::EditScores, _)
            | (Self::AddNewScore(_), _)
            | (Self::ChangeScore { .. }, _)
            | (Self::ScoreEditComplete { .. }, _)
            | (Self::PenaltyOverview, _)
            | (Self::WarningOverview, _)
            | (Self::FoulOverview, _)
            | (Self::Scroll { .. }, _)
            | (Self::ShowSummaryFrom { .. }, _)
            | (Self::PenaltyOverviewComplete { .. }, _)
            | (Self::WarningOverviewComplete { .. }, _)
            | (Self::FoulOverviewComplete { .. }, _)
            | (Self::ChangeKind(_), _)
            | (Self::ChangeInfraction(_), _)
            | (Self::PenaltyEditComplete { .. }, _)
            | (Self::WarningEditComplete { .. }, _)
            | (Self::FoulEditComplete { .. }, _)
            | (Self::KeypadPage(_), _)
            | (Self::KeypadButtonPress(_), _)
            | (Self::SelectPlayerNumber(_), _)
            | (Self::ChangeColor(_), _)
            | (Self::AddScoreComplete { .. }, _)
            | (Self::ShowGameDetails, _)
            | (Self::OpenNewDisplay, _)
            | (Self::OpenPortalDetailPage, _)
            | (Self::ClosePortalDetailPage, _)
            | (Self::ClosePortalAttentionAction, _)
            | (Self::PortalEvent(_), _)
            | (Self::PortalUiTick, _)
            | (Self::PortalRowTapped(_), _)
            | (Self::PortalForceSubmit(_), _)
            | (Self::PortalDiscardTapped(_), _)
            | (Self::RequestPortalRefresh, _)
            | (Self::LookForEventList, _)
            | (Self::RequestGameRestart, _)
            | (Self::PortalRefreshFinished, _)
            | (Self::PortalRetryAll, _)
            | (Self::ShowWarnings, _)
            | (Self::EditGameConfig, _)
            | (Self::EditGameConfigPage(_), _)
            | (Self::ChangeConfigPage(_), _)
            | (Self::ApplyConfigPage(_), _)
            | (Self::CancelConfigPage(_), _)
            | (Self::ConfigEditComplete, _)
            | (Self::EditParameter(_), _)
            | (Self::EditCountdown, _)
            | (Self::EditSuddenDeath, _)
            | (Self::SetSuddenDeathAllowed(_), _)
            | (Self::SetSuddenDeathMaxSet(_), _)
            | (Self::SelectParameter(_), _)
            | (Self::ParameterEditComplete { .. }, _)
            | (Self::ParameterSelected(_, _), _)
            | (Self::ToggleBoolParameter(_), _)
            | (Self::SelectGameSource(_), _)
            | (Self::SwitchGameSource(_), _)
            | (Self::CustomSiteUrlChanged(_), _)
            | (Self::CycleParameter(_), _)
            | (Self::SelectLanguage(_), _)
            | (Self::LanguageSelectComplete { .. }, _)
            | (Self::SelectBuzzer(_), _)
            | (Self::TestBuzzer, _)
            | (Self::RequestRemoteId, _)
            | (Self::UpdateAudioOutput, _)
            | (Self::GotRemoteId(_), _)
            | (Self::DeleteRemote(_), _)
            | (Self::ConfirmationSelected(_), _)
            | (Self::TeamTimeout(_, _), _)
            | (Self::RefTimeout(_), _)
            | (Self::PenaltyShot(_), _)
            | (Self::EndTimeout, _)
            | (Self::CancelTimeout, _)
            | (Self::ConfirmScores(_), _)
            | (Self::ConfirmFinalScore { .. }, _)
            | (Self::AddGoalInConfirm, _)
            | (Self::AutoConfirmScores(_), _)
            | (Self::RecvEventList(_), _)
            | (Self::EventListFailed { .. }, _)
            | (Self::EventFetchFailed { .. }, _)
            | (Self::RecvTeamsList(_, _, _), _)
            | (Self::RecvTeamRoster(_, _, _), _)
            | (Self::RecvSchedule(_, _, _), _)
            | (Self::RecvPortalToken(_, _, _), _)
            | (Self::PortalLoginFailed(_, _), _)
            | (Self::RecvTokenStatus(_, _, _), _)
            | (Self::StopClock, _)
            | (Self::StartClock, _)
            | (Self::BeepTestStart, _)
            | (Self::BeepTestStop, _)
            | (Self::BeepTestReset, _)
            | (Self::BeepTestTick, _)
            | (Self::BeepTestOpenSettings, _)
            | (Self::BeepTestCloseSettings, _)
            | (Self::BeepTestEditOpenLanguage, _)
            | (Self::BeepTestLanguageCancel, _)
            | (Self::BeepTestLanguageApply, _)
            | (Self::BeepTestEditOpenSound, _)
            | (Self::BeepTestSoundSettingsSave, _)
            | (Self::BeepTestSoundSettingsCancel, _)
            | (Self::BeepTestEditOpenLevels, _)
            | (Self::BeepTestEditSelectLevel(_), _)
            | (Self::BeepTestEditCountInc, _)
            | (Self::BeepTestEditCountDec, _)
            | (Self::BeepTestEditDurationInc, _)
            | (Self::BeepTestEditDurationDec, _)
            | (Self::BeepTestEditAddLevel, _)
            | (Self::BeepTestEditRemoveLevel, _)
            | (Self::BeepTestEditSelectPreset(_), _)
            | (Self::BeepTestEditLevelsSave, _)
            | (Self::BeepTestEditLevelsCancel, _)
            | (Self::BeepTestEditOpenBuzzer, _)
            | (Self::BeepTestSelectBuzzer(_), _)
            | (Self::BeepTestTestBuzzer, _)
            | (Self::BeepTestBuzzerSave, _)
            | (Self::BeepTestBuzzerCancel, _)
            | (Self::BeepTestRestartToApply, _)
            | (Self::BeepTestCycleDisplayLayout, _)
            | (Self::CycleDisplayMode, _)
            | (Self::AlarmPressed, _)
            | (Self::AlarmReleased, _)
            | (Self::SpacebarPressed, _)
            | (Self::SpacebarReleased, _)
            | (Self::AlarmDelayElapsed(_), _)
            | (Self::TimeoutRevivePressed(_), _)
            | (Self::TimeoutReviveReleased(_), _)
            | (Self::TimeoutReviveHoldElapsed(_, _), _)
            | (Self::TimeUpdaterStarted(_), _)
            | (Self::OpenUpdatesPage, _)
            | (Self::UpdatesCheck, _)
            | (Self::UpdatesConfirmInstall, _)
            | (Self::UpdatesRevert, _)
            | (Self::UpdatesConfirmRevert, _)
            | (Self::UpdatesCheckDone(_), _)
            | (Self::UpdatesDownloaded(_), _)
            | (Self::UpdatesVerified(_), _)
            | (Self::UpdatesInstalled(_), _)
            | (Self::UpdatesBack, _)
            | (Self::UpdaterHealthyCheck, _)
            | (Self::SetCourtCount(_), _)
            | (Self::SetTeamTimeoutCount(_), _)
            | (Self::SetTeamTimeoutLength(_), _)
            | (Self::OpenPowerPage, _)
            | (Self::ClosePowerPage, _)
            | (Self::PowerAction(_), _)
            | (Self::Tap { .. }, _)
            | (Self::NoAction, _) => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateUiError {
    NoInternet,
    RateLimited,
    BadDownload,
    NoSpace,
    NotWritable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateUiState {
    Unknown,
    /// Idle state shown once at startup after the safety net auto-reverted a
    /// failed update. Behaves like an idle page (offers a fresh check).
    RolledBack,
    Checking,
    UpToDate,
    UpdateAvailable,
    Downloading,
    Verifying,
    Installing,
    Restarting,
    RevertConfirm,
    Error(UpdateUiError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigPage {
    Main,
    Game,
    Sound,
    Display,
    App,
    User,
    Remotes(usize, bool),
    Language,
    Buzzer,
    /// The custom site's URL editor, reached from the SITE row. The flag is
    /// whether the "that address is not usable" message is showing: Apply
    /// validates and, when it fails, keeps the page open with the flag set.
    CustomSite(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthParameter {
    Half,
    HalfTime,
    GameBlock,
    MinimumBetweenGame,
    PreOvertime,
    OvertimeHalf,
    OvertimeHalfTime,
    PreSuddenDeath,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListableParameter {
    Event,
    Court,
    Game,
}

/// The kind of screen a tap was drawn on: the *type* of screen, never the values
/// on it. One variant per `AppState` variant, built by `screen_kind`. Values that
/// change while a screen stays up (a typed number, scores, durations, scroll
/// positions) are deliberately left out, so a tap still lands when they change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenKind {
    MainPage,
    TimeEdit,
    ScoreEdit,
    PenaltyOverview,
    WarningOverview,
    FoulOverview,
    Keypad(KeypadKind),
    GameDetailsPage,
    WarningsSummaryPage,
    PowerPage,
    EditGameConfig(ConfigPageKind),
    ParameterEditor(LengthParameter),
    CountdownEditor,
    SuddenDeathEditor,
    ParameterList(ListableParameter),
    Confirmation(ConfirmationKindTag),
    ConfirmScores,
    PortalDetailPage,
    PortalAttentionAction,
    BeepTestPage,
    BeepTestSettings(super::BeepTestConfigPage),
    Updates,
}

/// Which settings page is showing, without its values. One variant per
/// `ConfigPage` variant: the remotes page's selection and listening flag, and the
/// custom-site page's error flag, change while the page stays up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigPageKind {
    Main,
    Game,
    Sound,
    Display,
    App,
    User,
    Remotes,
    Language,
    Buzzer,
    CustomSite,
}

/// Which keypad is showing, without anything typed or selected on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeypadKind {
    AddScore,
    Penalty,
    GameNumber,
    TeamTimeouts,
    FoulAdd,
    WarningAdd,
    PortalLogin,
}

/// Which confirmation is showing, without its payload. One variant per
/// `ConfirmationKind` variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmationKindTag {
    Error,
    UwhPortalLinkFailed,
    UwhPortalKeyUnusable,
    GameNumberChangedFromApply,
    GameConfigChangedFromApply,
    UwhPortalIncompleteFromApply,
    SwitchToManualFromApply,
    PortalTenantSwitch,
    SiteLockedByGame,
    ResultsWaiting,
    LinkLockedByGame,
    SourceSwitchClearsSelection,
    RestartGame,
    RestartLockedByGame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoolGameParameter {
    OvertimeAllowed,
    // Emitted by the 2 Halves / 1 Period selector in the Half Length parameter
    // editor (surfaced per the former ADR-009 Task 14 TODO). Toggles the staged
    // `single_half` choice held in AppState::ParameterEditor.
    SingleHalf,
    /// Emitted by the TEAM SCORE button on the goal page. Toggles
    /// `KeypadPage::AddScore`'s `team_score`, mirroring `TeamWarning`.
    TeamScore,
    WhiteOnRight,
    SoundEnabled,
    RefAlertEnabled,
    AutoSoundStartPlay,
    AutoSoundStopPlay,
    HideTime,
    ScorerCapNum,
    FoulsAndWarnings,
    ShowBehindScheduleTime,
    TeamWarning,
    TimeoutsCountedPerHalf,
    ConfirmScore,
    AudibleCountdown,
    /// Emitted by FORCE KEYPAD NUMBERS on the App options page. Toggles the
    /// staged `force_keypad_numbers`; the button is greyed, and so emits
    /// nothing, while TRACK CAP NUMBER is off.
    ForceKeypadNumbers,
    /// Emitted by LIVE UPDATES on the App options page. Toggles the staged
    /// `live_updates`.
    LiveUpdates,
    ManualAlarmEnabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CyclingParameter {
    RemoteBuzzerSound(usize),
    AlertVolume,
    AboveWaterVol,
    UnderWaterVol,
    Mode,
    Brightness,
    FrontDisplayLayout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollOption {
    Black,
    White,
    Equal,
    GameParameter,
    PortalDetail,
}

/// One of the two lists on the fouls and warnings summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummaryList {
    Fouls,
    Warnings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeypadPage {
    AddScore {
        /// `None` until a team is tapped: opened from the score-confirmation page,
        /// the page does not guess which team scored. During play the GOAL button
        /// names the team, so it is always set.
        color: Option<GameColor>,
        /// Set when the operator has explicitly attributed the goal to the team
        /// rather than to a player — an unknown scorer, or a penalty goal where
        /// no individual is credited. Mirrors `WarningAdd`'s `team_warning`: it
        /// greys the number panel, and it is what lets APPLY tell "the team
        /// scored" apart from "nobody chosen yet".
        team_score: bool,
        /// Opened from the score-confirmation page: the goal is added inside the
        /// open window, and APPLY and CANCEL both go back there.
        confirming: bool,
    },
    Penalty(
        Option<(GameColor, usize)>,
        GameColor,
        PenaltyKind,
        Infraction,
    ),
    /// Carries the staged court count, so CANCEL discards a court change the
    /// same way it discards a typed number. Mirrors `TeamTimeouts`.
    GameNumber(u8),
    TeamTimeouts(Duration, bool),
    FoulAdd {
        origin: Option<(Option<GameColor>, usize)>,
        color: Option<GameColor>,
        infraction: Infraction,
        ret_to_overview: bool,
    },
    WarningAdd {
        origin: Option<(GameColor, usize)>,
        color: GameColor,
        infraction: Infraction,
        team_warning: bool,
        ret_to_overview: bool,
    },
    PortalLogin(u32, bool),
}

impl KeypadPage {
    pub fn max_val(&self) -> u32 {
        match self {
            Self::AddScore { .. }
            | Self::Penalty(_, _, _, _)
            | Self::FoulAdd { .. }
            | Self::WarningAdd { .. } => 99,
            Self::TeamTimeouts(_, _) => 999,
            Self::GameNumber(_) => 9999,
            Self::PortalLogin(_, _) => 999_999,
        }
    }

    pub fn text(&self) -> String {
        match self {
            Self::AddScore { .. }
            | Self::Penalty(_, _, _, _)
            | Self::FoulAdd { .. }
            | Self::WarningAdd { .. } => fl!("player-number"),
            Self::GameNumber(_) => fl!("game-number"),
            Self::TeamTimeouts(_, true) => fl!("num-tos-per-half"),
            Self::TeamTimeouts(_, false) => fl!("num-tos-per-game"),
            Self::PortalLogin(_, _) => fl!("portal-login-code"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeypadButton {
    Zero,
    One,
    Two,
    Three,
    Four,
    Five,
    Six,
    Seven,
    Eight,
    Nine,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmationOption {
    DiscardChanges,
    GoBack,
    EndGameAndApply,
    KeepGameAndApply,
    // Offered by ConfirmationKind::PortalTenantSwitch — restarts the app on the
    // new Mode/portal. Raised by apply_app_options (Task 9); handled in Task 8.
    RestartAndApply,
    // Offered by ConfirmationKind::SourceSwitchClearsSelection — performs the
    // source switch the tap asked for. The existing variants each carry a
    // specific meaning (DiscardChanges, RestartAndApply, and so on) that would
    // be wrong here; `GoBack` already carries the "return with nothing
    // committed" meaning Cancel needs, so only the affirmative is new.
    SwitchSource,
    // Offered by ConfirmationKind::RestartGame — restarts the game in play. Its
    // own variant because none of the others means "discard this game and go
    // back to the break before it"; `GoBack` again serves as the way out.
    RestartGame,
    // Offered by ConfirmationKind::ResultsWaiting — opens the portal detail
    // page so the operator can see the results that are waiting to be sent.
    SeeQueuedResults,
    // Offered by ConfirmationKind::ResultsWaiting — discards the waiting
    // results and carries out the switch. Not `SwitchSource`, which means
    // "switch and clear the selection" and discards nothing.
    SwitchAnyway,
}

/// The three actions offered on the operator power page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    /// Power the Raspberry Pi off (`systemctl poweroff`).
    ShutDownPi,
    /// Reboot the Raspberry Pi (`systemctl reboot`).
    RestartPi,
    /// Relaunch just the refbox app (reuses the existing restart path).
    RestartRefbox,
}
